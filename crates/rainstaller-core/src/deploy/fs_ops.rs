use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicU64, Ordering},
    },
};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    error::{AppError, Result, map_io_error},
    extract,
    state::{
        BackupEntry, DeployedFile, GameState, InstalledMod, backup_filename, normalize_path_key,
    },
};

use super::graph::other_enabled_owns;

const IO_BUF_SIZE: usize = 64 * 1024;
const MAX_TMP_ATTEMPTS: usize = 128;
static SNAP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn rainstaller_dir(game_dir: &Path) -> PathBuf {
    game_dir.join(".rainstaller")
}

pub fn disabled_root(game_dir: &Path) -> PathBuf {
    rainstaller_dir(game_dir).join("disabled")
}

pub fn disabled_mod_dir(game_dir: &Path, mod_id: &str) -> PathBuf {
    disabled_root(game_dir).join(mod_id)
}

pub fn backups_dir(game_dir: &Path) -> PathBuf {
    rainstaller_dir(game_dir).join("backups")
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(prefix, _)| prefix);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub(crate) fn validate_mod_id_segment(mod_id: &str) -> Result<()> {
    if mod_id.is_empty()
        || mod_id == "."
        || mod_id == ".."
        || mod_id.contains(['/', '\\', '\0', ':'])
        || mod_id.ends_with('.')
        || mod_id.ends_with(' ')
        || is_windows_reserved_name(mod_id)
    {
        return Err(AppError::InvalidInput(format!("invalid mod id {mod_id:?}")));
    }
    Ok(())
}

pub(crate) fn join_rel_path(root: &Path, rel_path: &str) -> Result<PathBuf> {
    let norm = extract::normalize_rel_path(rel_path)?;
    let mut out = root.to_path_buf();
    for seg in norm.split('/') {
        out.push(seg);
    }
    Ok(out)
}

pub(super) struct TempFileGuard {
    path: PathBuf,
    active: bool,
}

impl TempFileGuard {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    pub(super) fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(crate) struct ActiveOpGuard {
    pub(super) active_ops: Arc<StdMutex<HashMap<String, (u64, CancellationToken)>>>,
    pub(super) mod_id: String,
    pub(super) id: u64,
    pub(super) token: CancellationToken,
}

impl Drop for ActiveOpGuard {
    fn drop(&mut self) {
        self.token.cancel();
        let mut map = self.active_ops.lock().unwrap_or_else(|e| e.into_inner());
        if map
            .get(&self.mod_id)
            .is_some_and(|(stored_id, _)| *stored_id == self.id)
        {
            map.remove(&self.mod_id);
        }
    }
}

/// Reversible filesystem transaction that automatically rolls back on drop unless committed.
pub(super) struct DeployTxn {
    rollbacks: Vec<Box<dyn FnOnce() + Send>>,
    committed: bool,
}

impl DeployTxn {
    pub(super) fn new() -> Self {
        Self {
            rollbacks: Vec::new(),
            committed: false,
        }
    }

    pub(super) fn push<F>(&mut self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        self.rollbacks.push(Box::new(f));
    }

    pub(super) fn commit(mut self) {
        self.committed = true;
        self.rollbacks.clear();
    }

    pub(super) fn rollback(mut self) {
        self.committed = true;
        while let Some(undo) = self.rollbacks.pop() {
            undo();
        }
    }
}

impl Drop for DeployTxn {
    fn drop(&mut self) {
        if !self.committed {
            while let Some(undo) = self.rollbacks.pop() {
                undo();
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct FileSpec {
    pub(super) rel_path: String,
    pub(super) sha256: String,
    pub(super) size: u64,
    pub(super) preserve: bool,
}

pub(super) enum ModSource {
    Stage(PathBuf),
    Disabled(PathBuf),
}

impl ModSource {
    pub(super) fn dir(&self) -> &Path {
        match self {
            Self::Stage(p) | Self::Disabled(p) => p,
        }
    }

    pub(super) fn is_disabled(&self) -> bool {
        matches!(self, Self::Disabled(_))
    }
}

pub(super) struct PlannedMod {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) version: String,
    pub(super) role: String,
    pub(super) requires: Vec<String>,
    pub(super) conflicts: Vec<String>,
    pub(super) files: Vec<FileSpec>,
    pub(super) prev_files: HashMap<String, DeployedFile>,
    pub(super) is_reenable: bool,
    pub(super) existing: Option<InstalledMod>,
    pub(super) source: ModSource,
}

pub(super) struct UndeployOutcome {
    pub(super) updated_files: Vec<DeployedFile>,
    pub(super) deleted_backup_keys: Vec<String>,
    pub(super) deleted_backup_paths: Vec<PathBuf>,
}

pub(super) fn same_path_cmp(a: &Path, b: &Path) -> bool {
    let sa = a.to_string_lossy();
    let sb = b.to_string_lossy();
    let na = sa.replace('/', "\\").trim_end_matches('\\').to_string();
    let nb = sb.replace('/', "\\").trim_end_matches('\\').to_string();
    if cfg!(windows) {
        na.eq_ignore_ascii_case(&nb)
    } else {
        a == b
    }
}

pub(super) fn is_regular_file(path: &Path) -> Result<bool> {
    match fs::metadata(path) {
        Ok(meta) => Ok(meta.is_file()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(map_io_error(err, path)),
    }
}

pub(super) fn rename_same_volume_sync(src: &Path, dst: &Path) -> Result<()> {
    fs::rename(src, dst).map_err(|err| map_io_error(err, dst))
}

pub(super) fn hash_file_sync(path: &Path, token: &CancellationToken) -> Result<(String, u64)> {
    let mut file = File::open(path).map_err(|err| map_io_error(err, path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; IO_BUF_SIZE];
    let mut total: u64 = 0;
    loop {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let n = file.read(&mut buf).map_err(|err| map_io_error(err, path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((hex::encode(hasher.finalize()), total))
}

pub(super) fn copy_file_atomic_sync(
    src: &Path,
    dst: &Path,
    token: &CancellationToken,
) -> Result<()> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }
    let file_name = dst
        .file_name()
        .ok_or_else(|| AppError::InvalidInput("destination path has no file name".into()))?;
    let dir = match dst.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
            parent
        }
        _ => Path::new("."),
    };

    let mut input = File::open(src).map_err(|err| map_io_error(err, src))?;
    let pid = std::process::id();
    let mut created = None;
    for _ in 0..MAX_TMP_ATTEMPTS {
        let seq = SNAP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = dir.join(format!("{}.{pid}.{seq}.tmp", file_name.to_string_lossy()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => {
                created = Some((tmp_path, file));
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(map_io_error(err, tmp_path)),
        }
    }

    let (tmp_path, mut out) = created.ok_or_else(|| {
        AppError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary file",
        ))
    })?;
    let mut guard = TempFileGuard::new(tmp_path.clone());

    let mut buf = [0u8; IO_BUF_SIZE];
    loop {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let n = input.read(&mut buf).map_err(|err| map_io_error(err, src))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])
            .map_err(|err| map_io_error(err, &tmp_path))?;
    }
    out.sync_all().map_err(|err| map_io_error(err, &tmp_path))?;
    drop(out);
    drop(input);

    fs::rename(&tmp_path, dst).map_err(|err| map_io_error(err, dst))?;
    guard.disarm();
    Ok(())
}

pub(super) fn alloc_snap_path(snap_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(snap_dir).map_err(|err| map_io_error(err, snap_dir))?;
    let seq = SNAP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(snap_dir.join(format!("snap-{seq}.bin")))
}

pub(super) enum DisabledFileCheck {
    Complete,
    MissingPayload,
    MissingPreservedConfig(String),
}

pub(super) fn check_disabled_files(
    game_dir: &Path,
    disabled_dir: &Path,
    files: &[DeployedFile],
    token: &CancellationToken,
) -> Result<DisabledFileCheck> {
    if files.is_empty() && !disabled_dir.is_dir() {
        return Ok(DisabledFileCheck::MissingPayload);
    }
    for f in files {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        if f.preserve && f.preserved_on_disable {
            let p = join_rel_path(game_dir, &f.rel_path)?;
            if !is_regular_file(&p)? {
                return Ok(DisabledFileCheck::MissingPreservedConfig(
                    f.rel_path.clone(),
                ));
            }
            continue;
        }
        let p = join_rel_path(disabled_dir, &f.rel_path)?;
        if !is_regular_file(&p)? {
            return Ok(DisabledFileCheck::MissingPayload);
        }
    }
    Ok(DisabledFileCheck::Complete)
}

pub(super) fn is_user_modified(
    cur_sha: &str,
    deployed_sha: &str,
    backup: Option<&BackupEntry>,
) -> bool {
    if cur_sha.eq_ignore_ascii_case(deployed_sha) {
        return false;
    }
    if let Some(bak) = backup
        && cur_sha.eq_ignore_ascii_case(&bak.sha256)
    {
        return false;
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn deploy_mod_files_blocking(
    txn: &mut DeployTxn,
    game_dir: &Path,
    snap_dir: &Path,
    source: &ModSource,
    files: &[FileSpec],
    prev_files: &HashMap<String, DeployedFile>,
    existing_backups: &BTreeMap<String, BackupEntry>,
    pending_backups: &mut BTreeMap<String, BackupEntry>,
    is_reenable: bool,
    update_in_place: bool,
    token: &CancellationToken,
) -> Result<Vec<DeployedFile>> {
    let mut deployed = Vec::with_capacity(files.len());
    let bak_dir = backups_dir(game_dir);
    let move_from_disabled = source.is_disabled();

    for f in files {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let key = normalize_path_key(&f.rel_path);
        let src_path = join_rel_path(source.dir(), &f.rel_path)?;
        let dst_path = join_rel_path(game_dir, &f.rel_path)?;

        let dst_exists = match fs::metadata(&dst_path) {
            Ok(meta) => {
                if meta.is_dir() {
                    return Err(AppError::Validation {
                        message: format!("destination {:?} is a directory", f.rel_path),
                        details: None,
                    });
                }
                true
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
            Err(err) => return Err(map_io_error(err, &dst_path)),
        };

        let mut has_backup =
            existing_backups.contains_key(&key) || pending_backups.contains_key(&key);

        // Config Preservation Rule 2: check before validating src_path because preserved
        // configs stay on disk during disable rather than moving into .rainstaller/disabled/.
        if is_reenable
            && dst_exists
            && f.preserve
            && prev_files.get(&key).is_some_and(|p| p.preserved_on_disable)
        {
            deployed.push(DeployedFile {
                rel_path: f.rel_path.clone(),
                sha256: f.sha256.clone(),
                size: f.size,
                backed_up: has_backup,
                preserve: true,
                preserved_on_disable: false,
            });
            continue;
        }

        let src_meta = fs::metadata(&src_path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                let missing_preserved = move_from_disabled
                    && is_reenable
                    && !dst_exists
                    && f.preserve
                    && prev_files.get(&key).is_some_and(|p| p.preserved_on_disable);
                let message = if missing_preserved {
                    format!(
                        "preserved config {:?} is missing from the game folder; run Repair to restore it",
                        f.rel_path
                    )
                } else {
                    format!("staged file missing: {:?}", f.rel_path)
                };
                AppError::NotFound {
                    resource: "payload".into(),
                    message,
                }
            } else {
                map_io_error(err, &src_path)
            }
        })?;
        if !src_meta.is_file() {
            return Err(AppError::NotFound {
                resource: "payload".into(),
                message: format!("staged path is not a regular file: {:?}", f.rel_path),
            });
        }

        let mut created_backup_path: Option<PathBuf> = None;
        let mut prev_snapshot_path: Option<PathBuf> = None;

        if dst_exists {
            let owned_by_self = prev_files.contains_key(&key);
            if !has_backup && !(update_in_place && owned_by_self) {
                fs::create_dir_all(&bak_dir).map_err(|err| map_io_error(err, &bak_dir))?;
                let bak_name = backup_filename(&f.rel_path);
                let bak_path = bak_dir.join(&bak_name);
                let (orig_sha, orig_size) = hash_file_sync(&dst_path, token)?;
                copy_file_atomic_sync(&dst_path, &bak_path, token)?;
                created_backup_path = Some(bak_path);
                pending_backups.insert(
                    key.clone(),
                    BackupEntry {
                        rel_path: f.rel_path.clone(),
                        backup_file: bak_name,
                        sha256: orig_sha,
                        size: orig_size,
                    },
                );
                has_backup = true;
            } else {
                let snap_path = alloc_snap_path(snap_dir)?;
                copy_file_atomic_sync(&dst_path, &snap_path, token)?;
                prev_snapshot_path = Some(snap_path);
            }
        }

        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
        }

        if let Err(err) = rename_same_volume_sync(&src_path, &dst_path) {
            if let Some(bak_path) = created_backup_path {
                let _ = fs::remove_file(&bak_path);
                pending_backups.remove(&key);
            }
            return Err(err);
        }

        let game_root_undo = game_dir.to_path_buf();
        if !dst_exists {
            let dst_undo = dst_path.clone();
            if move_from_disabled {
                let src_undo = src_path;
                txn.push(move || {
                    if let Some(parent) = src_undo.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = rename_same_volume_sync(&dst_undo, &src_undo);
                    prune_empty_dirs_sync(&dst_undo, &game_root_undo);
                });
            } else {
                txn.push(move || {
                    let _ = fs::remove_file(&dst_undo);
                    prune_empty_dirs_sync(&dst_undo, &game_root_undo);
                });
            }
        } else if let Some(bak_path) = created_backup_path {
            let dst_undo = dst_path.clone();
            if move_from_disabled {
                let src_undo = src_path;
                txn.push(move || {
                    if let Some(parent) = src_undo.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = rename_same_volume_sync(&dst_undo, &src_undo);
                    let _ = rename_same_volume_sync(&bak_path, &dst_undo);
                });
            } else {
                txn.push(move || {
                    let _ = rename_same_volume_sync(&bak_path, &dst_undo);
                });
            }
        } else if let Some(snap_path) = prev_snapshot_path {
            let dst_undo = dst_path.clone();
            if move_from_disabled {
                let src_undo = src_path;
                txn.push(move || {
                    if let Some(parent) = src_undo.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = rename_same_volume_sync(&dst_undo, &src_undo);
                    let _ = rename_same_volume_sync(&snap_path, &dst_undo);
                });
            } else {
                txn.push(move || {
                    let _ = rename_same_volume_sync(&snap_path, &dst_undo);
                });
            }
        }

        deployed.push(DeployedFile {
            rel_path: f.rel_path.clone(),
            sha256: f.sha256.clone(),
            size: f.size,
            backed_up: has_backup,
            preserve: f.preserve,
            preserved_on_disable: false,
        });
    }

    Ok(deployed)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn stash_mod_files_blocking(
    txn: &mut DeployTxn,
    game_dir: &Path,
    disabled_root_dir: &Path,
    mod_disabled_dir: &Path,
    mod_entry: &InstalledMod,
    gs: &GameState,
    exclude_mod_ids: &HashSet<String>,
    token: &CancellationToken,
) -> Result<UndeployOutcome> {
    let mut updated_files = mod_entry.files.clone();
    let mut deleted_backup_keys = Vec::new();
    let mut deleted_backup_paths = Vec::new();
    let bak_dir = backups_dir(game_dir);

    for (i, f) in mod_entry.files.iter().enumerate() {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let key = normalize_path_key(&f.rel_path);
        let dst_path = join_rel_path(game_dir, &f.rel_path)?;
        let stash_path = join_rel_path(mod_disabled_dir, &f.rel_path)?;

        let file_exists = is_regular_file(&dst_path)?;
        if !file_exists {
            updated_files[i].preserved_on_disable = false;
            if let Some(bak) = gs.backups.get(&key)
                && !other_enabled_owns(gs, exclude_mod_ids, &key)
            {
                let bak_path = bak_dir.join(&bak.backup_file);
                if is_regular_file(&bak_path)? {
                    copy_file_atomic_sync(&bak_path, &dst_path, token)?;
                    let dst_undo = dst_path.clone();
                    let game_root_undo = game_dir.to_path_buf();
                    txn.push(move || {
                        let _ = fs::remove_file(&dst_undo);
                        prune_empty_dirs_sync(&dst_undo, &game_root_undo);
                    });
                    deleted_backup_keys.push(key);
                    deleted_backup_paths.push(bak_path);
                } else {
                    deleted_backup_keys.push(key);
                }
            }
            continue;
        }

        if f.preserve {
            let (cur_sha, _) = hash_file_sync(&dst_path, token)?;
            if is_user_modified(&cur_sha, &f.sha256, gs.backups.get(&key)) {
                updated_files[i].preserved_on_disable = true;
                continue;
            }
        }

        updated_files[i].preserved_on_disable = false;

        if let Some(parent) = stash_path.parent() {
            fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
        }

        rename_same_volume_sync(&dst_path, &stash_path)?;

        // Register rollback BEFORE attempting backup restore so a failure in restore still moves stash back.
        let dst_undo = dst_path.clone();
        let stash_undo = stash_path.clone();
        let dr_undo = disabled_root_dir.to_path_buf();
        txn.push(move || {
            if let Some(parent) = dst_undo.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = rename_same_volume_sync(&stash_undo, &dst_undo);
            prune_empty_dirs_sync(&stash_undo, &dr_undo);
        });

        if let Some(bak) = gs.backups.get(&key)
            && !other_enabled_owns(gs, exclude_mod_ids, &key)
        {
            let bak_path = bak_dir.join(&bak.backup_file);
            if is_regular_file(&bak_path)? {
                // Keep .bak on disk until state.json commits.
                copy_file_atomic_sync(&bak_path, &dst_path, token)?;
                deleted_backup_keys.push(key);
                deleted_backup_paths.push(bak_path);
                continue;
            }
            deleted_backup_keys.push(key);
        }

        prune_empty_dirs_sync(&dst_path, game_dir);
    }

    Ok(UndeployOutcome {
        updated_files,
        deleted_backup_keys,
        deleted_backup_paths,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn remove_files_with_snapshot_blocking(
    txn: &mut DeployTxn,
    game_dir: &Path,
    snap_dir: &Path,
    files: &[DeployedFile],
    gs: &GameState,
    exclude_mod_ids: &HashSet<String>,
    remove_modified_configs: bool,
    token: &CancellationToken,
) -> Result<UndeployOutcome> {
    let mut updated_files = files.to_vec();
    let mut deleted_backup_keys = Vec::new();
    let mut deleted_backup_paths = Vec::new();
    let bak_dir = backups_dir(game_dir);

    for (i, f) in files.iter().enumerate() {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let key = normalize_path_key(&f.rel_path);
        let dst_path = join_rel_path(game_dir, &f.rel_path)?;

        let file_exists = is_regular_file(&dst_path)?;
        if file_exists && f.preserve && !remove_modified_configs {
            let (cur_sha, _) = hash_file_sync(&dst_path, token)?;
            if is_user_modified(&cur_sha, &f.sha256, gs.backups.get(&key)) {
                updated_files[i].preserved_on_disable = true;
                continue;
            }
        }

        updated_files[i].preserved_on_disable = false;

        let unshared_bak = gs
            .backups
            .get(&key)
            .filter(|_| !other_enabled_owns(gs, exclude_mod_ids, &key));

        if file_exists {
            let snap_path = alloc_snap_path(snap_dir)?;
            rename_same_volume_sync(&dst_path, &snap_path)?;
            let dst_undo = dst_path.clone();
            txn.push(move || {
                if let Some(parent) = dst_undo.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = rename_same_volume_sync(&snap_path, &dst_undo);
            });
        }

        if let Some(bak) = unshared_bak {
            let bak_path = bak_dir.join(&bak.backup_file);
            if is_regular_file(&bak_path)? {
                // Keep .bak on disk until state.json commits.
                copy_file_atomic_sync(&bak_path, &dst_path, token)?;
                if !file_exists {
                    let dst_undo = dst_path.clone();
                    let game_root_undo = game_dir.to_path_buf();
                    txn.push(move || {
                        let _ = fs::remove_file(&dst_undo);
                        prune_empty_dirs_sync(&dst_undo, &game_root_undo);
                    });
                }
                deleted_backup_keys.push(key);
                deleted_backup_paths.push(bak_path);
                continue;
            }
            deleted_backup_keys.push(key);
        }

        if file_exists {
            prune_empty_dirs_sync(&dst_path, game_dir);
        }
    }

    Ok(UndeployOutcome {
        updated_files,
        deleted_backup_keys,
        deleted_backup_paths,
    })
}

pub(super) fn prune_empty_dirs_sync(file_path: &Path, stop_root: &Path) {
    let Some(dir) = file_path.parent().map(Path::to_path_buf) else {
        return;
    };
    prune_empty_dir_chain(&dir, stop_root);
}

fn prune_empty_dir_chain(dir: &Path, stop_root: &Path) {
    let mut cur = dir.to_path_buf();
    loop {
        if same_path_cmp(&cur, stop_root) {
            return;
        }
        if !cur.starts_with(stop_root) {
            return;
        }
        let Ok(mut entries) = fs::read_dir(&cur) else {
            return;
        };
        if entries.next().is_some() {
            return;
        }
        if fs::remove_dir(&cur).is_err() {
            return;
        }
        let Some(parent) = cur.parent() else {
            return;
        };
        if parent == cur {
            return;
        }
        cur = parent.to_path_buf();
    }
}

/// Recursively removes empty directories under `dir` (and `dir` itself if empty).
/// Leaves any directory containing files or symlinks untouched.
pub(super) fn prune_empty_subtree(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            prune_empty_subtree(&entry.path());
        }
    }
    let _ = fs::remove_dir(dir);
}

pub(super) fn prune_empty_rainstaller_dirs(game_dir: &Path) {
    let rdir = rainstaller_dir(game_dir);
    let _ = fs::remove_dir(disabled_root(game_dir));
    let _ = fs::remove_dir(backups_dir(game_dir));
    let _ = fs::remove_dir(rdir.join("tmp"));
    let _ = fs::remove_dir(&rdir);
}
