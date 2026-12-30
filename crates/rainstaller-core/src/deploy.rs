//! Direct-install deployment engine with transactional rollback.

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

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedMutexGuard, OwnedRwLockReadGuard, broadcast};
use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    catalog::{Catalog, CatalogSource, Game, Mod, ModInstall},
    config::{Config, ConfigPatch, ConfigStore},
    download::{DownloadProgress, Downloader},
    error::{AppError, Result, map_io_error},
    extract::{self, ExtractLimits, ExtractOptions, StagedFile},
    loadout::LoadoutPlan,
    state::{
        BackupEntry, DeployedFile, GameState, InstalledMod, ModStatus, StateStore, backup_filename,
        normalize_path_key, now_rfc3339,
    },
    steam::{SteamDetector, verify_folder_sync},
    updater::AppUpdateStatus,
};

const IO_BUF_SIZE: usize = 64 * 1024;
const MAX_TMP_ATTEMPTS: usize = 128;
static SNAP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl From<&ModInstall> for ExtractOptions {
    fn from(install: &ModInstall) -> Self {
        Self {
            target_dir: install.target_dir.clone(),
            target_name: install.target_name.clone(),
            archive_root: install.archive_root.clone(),
            strip_components: install.strip_components,
            exclude: install.exclude.clone(),
            preserve_paths: install.preserve_paths.clone(),
        }
    }
}

/// Core events broadcast to UI/CLI subscribers.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CoreEvent {
    DownloadProgress(DownloadProgress),
    AppUpdateStatus(AppUpdateStatus),
    ModOp {
        game_id: String,
        mod_id: String,
        stage: String,
        percent: f64,
        message: String,
    },
    LoadoutProgress {
        game_id: String,
        step: usize,
        total: usize,
        mod_id: Option<String>,
        stage: String,
        message: String,
    },
    StateChanged {
        game_id: String,
    },
    CatalogSource {
        source: CatalogSource,
    },
}

/// Result returned by [`DeployEngine::install_mod`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub installed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
}

/// Result returned by [`DeployEngine::update_all`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAllResult {
    pub updated: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub failed: BTreeMap<String, String>,
    #[serde(default)]
    pub cancelled: bool,
}

/// Result returned by [`DeployEngine::apply_loadout`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutApplyResult {
    pub disabled: Vec<String>,
    pub installed: Vec<String>,
    pub updated: Vec<String>,
    pub enabled: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
}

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

struct TempFileGuard {
    path: PathBuf,
    active: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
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
    active_ops: Arc<StdMutex<HashMap<String, (u64, CancellationToken)>>>,
    mod_id: String,
    id: u64,
    token: CancellationToken,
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
struct DeployTxn {
    rollbacks: Vec<Box<dyn FnOnce() + Send>>,
    committed: bool,
}

impl DeployTxn {
    fn new() -> Self {
        Self {
            rollbacks: Vec::new(),
            committed: false,
        }
    }

    fn push<F>(&mut self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        self.rollbacks.push(Box::new(f));
    }

    fn commit(mut self) {
        self.committed = true;
        self.rollbacks.clear();
    }

    fn rollback(mut self) {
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
struct FileSpec {
    rel_path: String,
    sha256: String,
    size: u64,
    preserve: bool,
}

enum ModSource {
    Stage(PathBuf),
    Disabled(PathBuf),
}

impl ModSource {
    fn dir(&self) -> &Path {
        match self {
            Self::Stage(p) | Self::Disabled(p) => p,
        }
    }

    fn is_disabled(&self) -> bool {
        matches!(self, Self::Disabled(_))
    }
}

struct PlannedMod {
    id: String,
    name: String,
    version: String,
    role: String,
    requires: Vec<String>,
    conflicts: Vec<String>,
    files: Vec<FileSpec>,
    prev_files: HashMap<String, DeployedFile>,
    is_reenable: bool,
    existing: Option<InstalledMod>,
    source: ModSource,
}

struct UndeployOutcome {
    updated_files: Vec<DeployedFile>,
    deleted_backup_keys: Vec<String>,
    deleted_backup_paths: Vec<PathBuf>,
}

/// Direct-install deployment engine.
#[derive(Clone)]
pub struct DeployEngine {
    cfg_store: ConfigStore,
    state_store: StateStore,
    downloader: Downloader,
    steam_det: SteamDetector,
    events_tx: broadcast::Sender<CoreEvent>,
    op_lock: Arc<tokio::sync::RwLock<()>>,
    game_locks: Arc<tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    active_ops: Arc<StdMutex<HashMap<String, (u64, CancellationToken)>>>,
    next_op_id: Arc<AtomicU64>,
}

impl DeployEngine {
    pub fn new(
        cfg_store: ConfigStore,
        state_store: StateStore,
        downloader: Downloader,
        steam_det: SteamDetector,
        events_tx: broadcast::Sender<CoreEvent>,
    ) -> Self {
        Self {
            cfg_store,
            state_store,
            downloader,
            steam_det,
            events_tx,
            op_lock: Arc::new(tokio::sync::RwLock::new(())),
            game_locks: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
            active_ops: Arc::new(StdMutex::new(HashMap::new())),
            next_op_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<CoreEvent> {
        self.events_tx.subscribe()
    }

    pub fn cancel_operation(&self, mod_id: &str) -> bool {
        let dl_cancelled = self.downloader.cancel(mod_id);
        let token = {
            let map = self.active_ops.lock().unwrap_or_else(|e| e.into_inner());
            map.get(mod_id).map(|(_, token)| token.clone())
        };
        let op_cancelled = match token {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        };
        dl_cancelled || op_cancelled
    }

    // ---- pub(crate) accessors & helpers shared with reconcile.rs ----

    pub(crate) fn cfg_store(&self) -> &ConfigStore {
        &self.cfg_store
    }

    pub(crate) fn state_store(&self) -> &StateStore {
        &self.state_store
    }

    pub(crate) fn try_acquire_op(&self) -> Result<OwnedRwLockReadGuard<()>> {
        self.op_lock.clone().try_read_owned().map_err(|_| {
            AppError::Busy("cannot run mod operation while storage maintenance is running".into())
        })
    }

    pub(crate) async fn game_lock(&self, game_id: &str) -> OwnedMutexGuard<()> {
        let mutex = {
            let mut map = self.game_locks.lock().await;
            map.entry(game_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        mutex.lock_owned().await
    }

    pub(crate) async fn try_game_lock(&self, game_id: &str) -> Result<OwnedMutexGuard<()>> {
        let mutex = {
            let mut map = self.game_locks.lock().await;
            map.entry(game_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        mutex.try_lock_owned().map_err(|_| {
            AppError::Busy(format!(
                "cannot run while another operation is active for {game_id}"
            ))
        })
    }

    pub(crate) fn emit(&self, event: CoreEvent) {
        let _ = self.events_tx.send(event);
    }

    pub(crate) fn emit_op(
        &self,
        game_id: &str,
        mod_id: &str,
        stage: &str,
        percent: f64,
        message: impl Into<String>,
    ) {
        self.emit(CoreEvent::ModOp {
            game_id: game_id.to_string(),
            mod_id: mod_id.to_string(),
            stage: stage.to_string(),
            percent,
            message: message.into(),
        });
    }

    fn emit_loadout_progress(
        &self,
        game_id: &str,
        step: usize,
        total: usize,
        mod_id: Option<&str>,
        stage: &str,
        message: impl Into<String>,
    ) {
        self.emit(CoreEvent::LoadoutProgress {
            game_id: game_id.to_string(),
            step,
            total,
            mod_id: mod_id.map(str::to_string),
            stage: stage.to_string(),
            message: message.into(),
        });
    }

    async fn clear_vanilla_snapshot_if_needed(&self, game_id: &str) -> Result<()> {
        let gid = game_id.to_string();
        let cleared = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&gid);
                if cur_gs.vanilla_snapshot.is_empty() {
                    Ok(false)
                } else {
                    cur_gs.vanilla_snapshot.clear();
                    Ok(true)
                }
            })
            .await?;
        if cleared {
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
        }
        Ok(())
    }

    pub(crate) fn next_stage_op_id(&self, prefix: &str, _mod_id: &str) -> String {
        let seq = self.next_op_id.fetch_add(1, Ordering::Relaxed);
        let safe_prefix: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let safe_prefix = if safe_prefix.is_empty() {
            "op"
        } else {
            &safe_prefix
        };
        format!("{safe_prefix}-{seq}")
    }

    pub(crate) fn register_active_op(
        &self,
        mod_id: &str,
        parent: &CancellationToken,
    ) -> (CancellationToken, ActiveOpGuard) {
        let child = parent.child_token();
        let id = self.next_op_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut map = self.active_ops.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(mod_id.to_string(), (id, child.clone()));
        }
        let guard = ActiveOpGuard {
            active_ops: self.active_ops.clone(),
            mod_id: mod_id.to_string(),
            id,
            token: child.clone(),
        };
        (child, guard)
    }

    pub(crate) fn configured_deployed_root(
        cfg: &Config,
        gs: &GameState,
        game_id: &str,
    ) -> Option<PathBuf> {
        gs.deployed_root
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                cfg.game_folders
                    .get(game_id)
                    .filter(|p| !p.as_os_str().is_empty())
            })
            .cloned()
    }

    pub(crate) fn resolve_deployed_game_dir(
        cfg: &Config,
        gs: &GameState,
        game_id: &str,
    ) -> Result<PathBuf> {
        let candidate = Self::configured_deployed_root(cfg, gs, game_id).ok_or_else(|| {
            AppError::GameExeMissing {
                game_id: game_id.to_string(),
                path: PathBuf::new(),
                executable: String::new(),
            }
        })?;

        let meta = fs::metadata(&candidate).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                AppError::GameExeMissing {
                    game_id: game_id.to_string(),
                    path: candidate.clone(),
                    executable: String::new(),
                }
            } else {
                map_io_error(err, &candidate)
            }
        })?;
        if !meta.is_dir() {
            return Err(AppError::GameExeMissing {
                game_id: game_id.to_string(),
                path: candidate,
                executable: String::new(),
            });
        }
        Ok(candidate)
    }

    pub(crate) async fn existing_deployed_dir_async(
        cfg: &Config,
        gs: &GameState,
        game_id: &str,
    ) -> Result<Option<PathBuf>> {
        let Some(candidate) = Self::configured_deployed_root(cfg, gs, game_id) else {
            return Ok(None);
        };
        tokio::task::spawn_blocking(move || match fs::metadata(&candidate) {
            Ok(meta) if meta.is_dir() => Ok(Some(candidate)),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(map_io_error(err, &candidate)),
        })
        .await?
    }

    pub(crate) async fn resolve_deployed_game_dir_async(
        cfg: &Config,
        gs: &GameState,
        game_id: &str,
    ) -> Result<PathBuf> {
        let cfg = cfg.clone();
        let gs = gs.clone();
        let game_id = game_id.to_string();
        tokio::task::spawn_blocking(move || Self::resolve_deployed_game_dir(&cfg, &gs, &game_id))
            .await?
    }

    pub(crate) fn has_enabled_mods(gs: &GameState) -> bool {
        gs.mods.values().any(|m| m.enabled)
    }

    pub(crate) fn hash_file(path: &Path, token: &CancellationToken) -> Result<(String, u64)> {
        hash_file_sync(path, token)
    }

    pub(crate) fn rename_same_volume(src: &Path, dst: &Path) -> Result<()> {
        rename_same_volume_sync(src, dst)
    }

    // ---- Public lifecycle API ----

    pub async fn install_mod(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<InstallResult> {
        validate_mod_id_segment(mod_id)?;
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;
        self.install_mod_locked(cat, game_id, mod_id, &token, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn stage_mod_for_enable(
        &self,
        game_id: &str,
        game_dir: &Path,
        gs: &GameState,
        cm: &Mod,
        stage_prefix: &str,
        op_token: &CancellationToken,
        stages: &mut Vec<StageDir>,
        ignore_mod_ids: &mut HashSet<String>,
        reenabled_ids: &mut Vec<String>,
    ) -> Result<Option<PlannedMod>> {
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        validate_mod_id_segment(&cm.id)?;

        let existing = gs.mods.get(&cm.id).cloned();
        if existing.as_ref().is_some_and(|m| m.enabled) {
            return Ok(None);
        }

        if let Some(ref ex) = existing {
            validate_mod_id_segment(&ex.id)?;
            let disabled_dir = disabled_mod_dir(game_dir, &ex.id);
            let ex_files = ex.files.clone();
            let gd_check = game_dir.to_path_buf();
            let dd_check = disabled_dir.clone();
            if matches!(
                run_blocking_cancellable(op_token, move |tok| {
                    check_disabled_files(&gd_check, &dd_check, &ex_files, &tok)
                })
                .await?,
                DisabledFileCheck::Complete
            ) {
                let specs = ex
                    .files
                    .iter()
                    .map(|f| FileSpec {
                        rel_path: f.rel_path.clone(),
                        sha256: f.sha256.clone(),
                        size: f.size,
                        preserve: f.preserve,
                    })
                    .collect();
                let prev_files = ex
                    .files
                    .iter()
                    .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                    .collect();
                ignore_mod_ids.insert(cm.id.clone());
                reenabled_ids.push(cm.id.clone());
                return Ok(Some(PlannedMod {
                    id: cm.id.clone(),
                    name: ex.name.clone(),
                    version: ex.version.clone(),
                    role: ex.role.clone(),
                    requires: ex.requires.clone(),
                    conflicts: cm.conflicts.clone(),
                    files: specs,
                    prev_files,
                    is_reenable: true,
                    existing: Some(ex.clone()),
                    source: ModSource::Disabled(disabled_dir),
                }));
            }
        }

        let stage_op_id = self.next_stage_op_id(stage_prefix, &cm.id);
        let stage =
            StageDir::create_cancellable(game_dir.to_path_buf(), stage_op_id, op_token).await?;
        let extract_dir = stage.path().join("extract").join(&cm.id);
        let staged = match self
            .download_and_extract(game_id, cm, stage.path(), &extract_dir, op_token)
            .await
        {
            Ok(files) => files,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                return Err(err);
            }
        };
        stages.push(stage);

        let specs = staged
            .into_iter()
            .map(|sf| FileSpec {
                rel_path: sf.rel_path,
                sha256: sf.sha256,
                size: sf.size,
                preserve: sf.preserve,
            })
            .collect();
        let prev_files = existing
            .as_ref()
            .map(|ex| {
                ex.files
                    .iter()
                    .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let is_reenable = existing.is_some();
        if is_reenable {
            reenabled_ids.push(cm.id.clone());
        }
        Ok(Some(PlannedMod {
            id: cm.id.clone(),
            name: cm.name.clone(),
            version: cm.version.clone(),
            role: cm.role.clone().unwrap_or_default(),
            requires: cm.requires.clone(),
            conflicts: cm.conflicts.clone(),
            files: specs,
            prev_files,
            is_reenable,
            existing,
            source: ModSource::Stage(extract_dir),
        }))
    }

    /// Assumes caller holds `_op_rw` (`try_acquire_op`) and `_game_guard` (`game_lock`).
    async fn install_mod_locked(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<InstallResult> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let game = find_catalog_game(cat, game_id)?;
        let game_dir = self.resolve_game_dir(&cfg, &gs, game).await?;

        if let Some(prev) = gs.deployed_root.as_deref()
            && Self::has_enabled_mods(&gs)
            && !same_path_cmp(prev, &game_dir)
        {
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: prev.to_path_buf(),
                target_root: game_dir,
            });
        }

        self.emit_op(game_id, mod_id, "resolving", 0.0, "Resolving dependencies");
        let topo_mods = match build_install_plan(cat, game_id, mod_id) {
            Ok(plan) => plan,
            Err(err) => {
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };
        let enabling_ids: Vec<String> = topo_mods
            .iter()
            .filter(|cm| !gs.mods.get(&cm.id).is_some_and(|m| m.enabled))
            .map(|cm| cm.id.clone())
            .collect();
        if let Err(err) = check_mod_conflicts(
            Some(cat),
            &gs,
            game_id,
            mod_id,
            &enabling_ids,
            ignore_stale_installed,
        ) {
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        let mut stages: Vec<StageDir> = Vec::new();
        let mut plan: Vec<PlannedMod> = Vec::new();
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        let mut reenabled_ids: Vec<String> = Vec::new();

        for cm in topo_mods {
            match self
                .stage_mod_for_enable(
                    game_id,
                    &game_dir,
                    &gs,
                    &cm,
                    "install",
                    &op_token,
                    &mut stages,
                    &mut ignore_mod_ids,
                    &mut reenabled_ids,
                )
                .await
            {
                Ok(Some(planned)) => plan.push(planned),
                Ok(None) => {}
                Err(err) => {
                    cleanup_stages(stages).await;
                    if !matches!(err, AppError::Cancelled) {
                        self.emit_op(game_id, &cm.id, "error", 0.0, err.to_string());
                    }
                    return Err(err);
                }
            }
        }

        if plan.is_empty() {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "done", 100.0, "Already installed");
            return Ok(InstallResult {
                installed: Vec::new(),
                notices: Vec::new(),
            });
        }

        if let Err(err) = check_collisions(&gs, &plan, &ignore_mod_ids) {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        let snap_stage = match StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id("install-snap", mod_id),
            &op_token,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                cleanup_stages(stages).await;
                return Err(err);
            }
        };
        let snap_dir = snap_stage.path().join("snaps");
        stages.push(snap_stage);

        let needs_bepinex_check = plan
            .iter()
            .any(|pm| pm.role.eq_ignore_ascii_case("framework"));
        let fw_label = plan
            .iter()
            .find(|pm| pm.role.eq_ignore_ascii_case("framework"))
            .map(|pm| {
                if pm.name.is_empty() {
                    pm.id.clone()
                } else {
                    pm.name.clone()
                }
            })
            .unwrap_or_default();

        let game_dir_bg = game_dir.clone();
        let existing_backups = gs.backups.clone();
        let gs_for_detect = gs.clone();
        let game_id_owned = game_id.to_string();
        let now = now_rfc3339();
        let mod_count = plan.len();
        let plan_for_commit = plan;

        let commit_res = run_blocking_cancellable(&op_token, move |tok| {
            let mut notices = Vec::new();
            if needs_bepinex_check && detect_unmanaged_bepinex(&game_dir_bg, &gs_for_detect) {
                notices.push(format!(
                    "Detected pre-existing unmanaged BepInEx/ directory in {}. Existing conflicting files are backed up before {} is deployed.",
                    game_dir_bg.display(),
                    fw_label
                ));
            }

            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();
            let mut deployed_mods: Vec<InstalledMod> = Vec::with_capacity(mod_count);
            let mut installed_ids: Vec<String> = Vec::with_capacity(mod_count);

            for pm in plan_for_commit {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }

                let deployed_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &existing_backups,
                    &mut pending_backups,
                    pm.is_reenable,
                    false,
                    &tok,
                ) {
                    Ok(files) => files,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };

                let installed_at = pm
                    .existing
                    .as_ref()
                    .filter(|m| !m.installed_at.is_empty())
                    .map(|m| m.installed_at.clone())
                    .unwrap_or_else(|| now.clone());

                deployed_mods.push(InstalledMod {
                    id: pm.id.clone(),
                    game_id: game_id_owned.clone(),
                    name: pm.name,
                    version: pm.version,
                    role: pm.role,
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: pm.requires,
                    conflicts: pm.conflicts,
                    installed_at,
                    updated_at: now.clone(),
                    files: deployed_files,
                });
                installed_ids.push(pm.id);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((txn, pending_backups, deployed_mods, installed_ids, notices))
        })
        .await;

        let (txn, pending_backups, deployed_mods, installed_ids, notices) = match commit_res {
            Ok(val) => val,
            Err(err) => {
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let game_id_upd = game_id.to_string();
        let game_dir_upd = game_dir.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                cur_gs.deployed_root = Some(game_dir_upd);
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                for m in deployed_mods {
                    cur_gs.mods.insert(m.id.clone(), m);
                }
                cur_gs.vanilla_snapshot.clear();
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        if !reenabled_ids.is_empty() {
            let gd = game_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let dr = disabled_root(&gd);
                for id in reenabled_ids {
                    let mod_dir = dr.join(id);
                    let _ = fs::remove_dir_all(&mod_dir);
                }
                let _ = fs::remove_dir(&dr);
            })
            .await;
        }

        cleanup_stages(stages).await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Install complete");
        Ok(InstallResult {
            installed: installed_ids,
            notices,
        })
    }

    pub async fn disable_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let target = gs.mods.get(mod_id).ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
        })?;
        if !target.enabled {
            return Ok(Vec::new());
        }

        let dependents = find_dependents(&gs, mod_id, true);
        if !dependents.is_empty() && !cascade {
            return Err(AppError::Dependents {
                mod_id: mod_id.to_string(),
                dependents,
            });
        }

        let mut order = dependents;
        order.push(mod_id.to_string());
        self.disable_order_locked(
            game_id, mod_id, "disable", &cfg, &gs, order, None, &op_token,
        )
        .await
    }

    pub async fn disable_all_mods(
        &self,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let enabled_ids: HashSet<String> = gs
            .mods
            .iter()
            .filter(|(_, m)| m.enabled)
            .map(|(id, _)| id.clone())
            .collect();
        if enabled_ids.is_empty() {
            return Ok(Vec::new());
        }

        let topo = sort_installed_mods_topo(&gs, &enabled_ids);
        let mut reverse_order = topo.clone();
        reverse_order.reverse();

        self.disable_order_locked(
            game_id,
            game_id,
            "disable-all",
            &cfg,
            &gs,
            reverse_order,
            Some(topo),
            &token,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn disable_order_locked(
        &self,
        game_id: &str,
        op_label: &str,
        stage_prefix: &str,
        cfg: &Config,
        gs: &GameState,
        order: Vec<String>,
        save_vanilla_snapshot: Option<Vec<String>>,
        op_token: &CancellationToken,
    ) -> Result<Vec<String>> {
        let existing_dir = Self::existing_deployed_dir_async(cfg, gs, game_id).await?;
        let order_set: HashSet<String> = order.iter().cloned().collect();

        let Some(game_dir) = existing_dir else {
            let deleted_backup_keys = collect_unshared_backup_keys(gs, &order, &order_set);
            let game_id_upd = game_id.to_string();
            let order_upd = order.clone();
            let order_set_upd = order_set.clone();
            let clear_snap = save_vanilla_snapshot.is_some();
            self.state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&game_id_upd);
                    for id in &order_upd {
                        cur_gs.mods.remove(id);
                    }
                    for key in deleted_backup_keys {
                        cur_gs.backups.remove(&key);
                    }
                    if clear_snap {
                        cur_gs.vanilla_snapshot.clear();
                    } else {
                        cur_gs
                            .vanilla_snapshot
                            .retain(|id| !order_set_upd.contains(id));
                    }
                    Ok(())
                })
                .await?;
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
            self.emit_op(game_id, op_label, "done", 100.0, "Disable complete");
            return Ok(order);
        };

        let stage = StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id(stage_prefix, op_label),
            op_token,
        )
        .await?;

        self.emit_op(
            game_id,
            op_label,
            "disabling",
            0.0,
            format!("Disabling {op_label}"),
        );

        let game_dir_bg = game_dir.clone();
        let gs_bg = gs.clone();
        let order_bg = order.clone();

        let block_res = run_blocking_cancellable(op_token, move |tok| {
            let mut txn = DeployTxn::new();
            let mut updated_files_by_mod: HashMap<String, Vec<DeployedFile>> = HashMap::new();
            let mut deleted_backup_keys: Vec<String> = Vec::new();
            let mut deleted_backup_paths: Vec<PathBuf> = Vec::new();
            let dr = disabled_root(&game_dir_bg);

            for id in &order_bg {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let Some(m) = gs_bg.mods.get(id) else {
                    continue;
                };
                if !m.enabled {
                    continue;
                }
                validate_mod_id_segment(id)?;
                let mod_disabled_dir = dr.join(id);
                let outcome = match stash_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &dr,
                    &mod_disabled_dir,
                    m,
                    &gs_bg,
                    &order_set,
                    &tok,
                ) {
                    Ok(o) => o,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                updated_files_by_mod.insert(id.clone(), outcome.updated_files);
                deleted_backup_keys.extend(outcome.deleted_backup_keys);
                deleted_backup_paths.extend(outcome.deleted_backup_paths);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((
                txn,
                updated_files_by_mod,
                deleted_backup_keys,
                deleted_backup_paths,
            ))
        })
        .await;

        let (txn, updated_files_by_mod, deleted_backup_keys, deleted_backup_paths) = match block_res
        {
            Ok(v) => v,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let now = now_rfc3339();
        let game_id_upd = game_id.to_string();
        let order_upd = order.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                for id in &order_upd {
                    if let Some(files) = updated_files_by_mod.get(id) {
                        let m = cur_gs.mods.get_mut(id).ok_or_else(|| AppError::NotFound {
                            resource: "mod".into(),
                            message: format!(
                                "mod {id:?} is not installed for game {game_id_upd:?}"
                            ),
                        })?;
                        m.files = files.clone();
                        m.enabled = false;
                        m.status = ModStatus::Ok;
                        m.updated_at = now.clone();
                    }
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                if let Some(snapshot) = save_vanilla_snapshot {
                    cur_gs.vanilla_snapshot = snapshot;
                }
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            let _ = stage.cleanup_async().await;
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for bak in deleted_backup_paths {
                let _ = fs::remove_file(&bak);
            }
            let _ = fs::remove_dir(backups_dir(&gd_cleanup));
        })
        .await;

        let _ = stage.cleanup_async().await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, op_label, "done", 100.0, "Disable complete");
        Ok(order)
    }

    pub async fn enable_mod(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        mod_id: &str,
        enable_deps: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let target = gs.mods.get(mod_id).ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
        })?;
        if target.enabled {
            return Ok(Vec::new());
        }

        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;

        let (order, disabled_deps, not_installed) = find_transitive_deps_for_enable(&gs, mod_id);
        if !not_installed.is_empty() || (!disabled_deps.is_empty() && !enable_deps) {
            let mut missing_deps = not_installed.clone();
            missing_deps.extend(disabled_deps.clone());
            return Err(AppError::MissingDeps {
                mod_id: mod_id.to_string(),
                missing_deps,
                disabled_deps,
                not_installed,
            });
        }

        self.enable_order_locked(
            cat, game_id, mod_id, "enable", &gs, &game_dir, &order, &op_token, None,
        )
        .await
    }

    pub async fn restore_vanilla_snapshot(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let installed_snap: HashSet<String> = gs
            .vanilla_snapshot
            .iter()
            .filter(|id| gs.mods.contains_key(*id))
            .cloned()
            .collect();
        let to_enable: HashSet<String> = installed_snap
            .into_iter()
            .filter(|id| gs.mods.get(id).is_some_and(|m| !m.enabled))
            .collect();

        if to_enable.is_empty() {
            if !gs.vanilla_snapshot.is_empty() {
                let gid = game_id.to_string();
                self.state_store
                    .update(move |cur| {
                        cur.ensure_game(&gid).vanilla_snapshot.clear();
                        Ok(())
                    })
                    .await?;
                self.emit(CoreEvent::StateChanged {
                    game_id: game_id.to_string(),
                });
            }
            return Ok(Vec::new());
        }

        let mut expanded = to_enable.clone();
        let mut to_enable_sorted: Vec<String> = to_enable.iter().cloned().collect();
        to_enable_sorted.sort();
        for id in &to_enable_sorted {
            let (dep_order, _, not_installed) = find_transitive_deps_for_enable(&gs, id);
            if !not_installed.is_empty() {
                return Err(AppError::MissingDeps {
                    mod_id: id.clone(),
                    missing_deps: not_installed.clone(),
                    disabled_deps: Vec::new(),
                    not_installed,
                });
            }
            expanded.extend(dep_order);
        }

        let order = sort_installed_mods_topo(&gs, &expanded);
        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;

        let res = self
            .enable_order_locked(
                cat,
                game_id,
                game_id,
                "restore-vanilla",
                &gs,
                &game_dir,
                &order,
                &token,
                None,
            )
            .await;

        if res.is_err() {
            // Clear snapshot if any enabled mod exists so UI state never drifts.
            let gid = game_id.to_string();
            let cleared = self
                .state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&gid);
                    if Self::has_enabled_mods(cur_gs) && !cur_gs.vanilla_snapshot.is_empty() {
                        cur_gs.vanilla_snapshot.clear();
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                })
                .await
                .unwrap_or(false);
            if cleared {
                self.emit(CoreEvent::StateChanged {
                    game_id: game_id.to_string(),
                });
            }
        }

        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn enable_order_locked(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        op_label: &str,
        stage_prefix: &str,
        gs: &GameState,
        game_dir: &Path,
        order: &[String],
        op_token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<Vec<String>> {
        if let Some(c) = cat {
            for id in order {
                if let Some(cm) = c.mods.iter().find(|m| m.game_id == game_id && m.id == *id)
                    && cm.requires_app_update
                {
                    let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
                    return Err(AppError::Validation {
                        message: format!("mod {:?} requires Rainstaller >= {min}", cm.id),
                        details: None,
                    });
                }
            }
        }
        if let Err(err) =
            check_mod_conflicts(cat, gs, game_id, op_label, order, ignore_stale_installed)
        {
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        let mut plan: Vec<PlannedMod> = Vec::with_capacity(order.len());
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        for id in order {
            validate_mod_id_segment(id)?;
            let m = gs.mods.get(id).ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {id:?} is not installed for game {game_id:?}"),
            })?;
            let disabled_dir = disabled_mod_dir(game_dir, id);
            let files_check = m.files.clone();
            let gd_check = game_dir.to_path_buf();
            let dd_check = disabled_dir.clone();
            match run_blocking_cancellable(op_token, move |tok| {
                check_disabled_files(&gd_check, &dd_check, &files_check, &tok)
            })
            .await?
            {
                DisabledFileCheck::Complete => {}
                DisabledFileCheck::MissingPreservedConfig(rel) => {
                    return Err(AppError::NotFound {
                        resource: "payload".into(),
                        message: format!(
                            "preserved config {rel:?} for disabled mod {id:?} is missing from the game folder; run Repair to restore it"
                        ),
                    });
                }
                DisabledFileCheck::MissingPayload => {
                    return Err(AppError::NotFound {
                        resource: "payload".into(),
                        message: format!(
                            "disabled payload missing for mod {id:?}; run Repair to restore missing files"
                        ),
                    });
                }
            }
            let specs = m
                .files
                .iter()
                .map(|f| FileSpec {
                    rel_path: f.rel_path.clone(),
                    sha256: f.sha256.clone(),
                    size: f.size,
                    preserve: f.preserve,
                })
                .collect();
            let prev_files = m
                .files
                .iter()
                .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                .collect();
            ignore_mod_ids.insert(id.clone());
            plan.push(PlannedMod {
                id: id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                role: m.role.clone(),
                requires: m.requires.clone(),
                conflicts: m.conflicts.clone(),
                files: specs,
                prev_files,
                is_reenable: true,
                existing: Some(m.clone()),
                source: ModSource::Disabled(disabled_dir),
            });
        }

        if let Err(err) = check_collisions(gs, &plan, &ignore_mod_ids) {
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        let stage = StageDir::create_cancellable(
            game_dir.to_path_buf(),
            self.next_stage_op_id(stage_prefix, op_label),
            op_token,
        )
        .await?;
        let snap_dir = stage.path().join("snaps");

        self.emit_op(
            game_id,
            op_label,
            "enabling",
            0.0,
            format!("Enabling {op_label}"),
        );

        let game_dir_bg = game_dir.to_path_buf();
        let existing_backups = gs.backups.clone();
        let enabled_ids: Vec<String> = plan.iter().map(|p| p.id.clone()).collect();
        let block_res = run_blocking_cancellable(op_token, move |tok| {
            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();
            let mut updated_files: HashMap<String, Vec<DeployedFile>> = HashMap::new();

            for pm in plan {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let deployed_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &existing_backups,
                    &mut pending_backups,
                    true,
                    false,
                    &tok,
                ) {
                    Ok(files) => files,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                updated_files.insert(pm.id, deployed_files);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((txn, pending_backups, updated_files))
        })
        .await;

        let (txn, pending_backups, updated_files) = match block_res {
            Ok(v) => v,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let now = now_rfc3339();
        let game_id_upd = game_id.to_string();
        let game_dir_upd = game_dir.to_path_buf();
        let enabled_ids_upd = enabled_ids.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                cur_gs.deployed_root = Some(game_dir_upd);
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                for id in &enabled_ids_upd {
                    let m = cur_gs.mods.get_mut(id).ok_or_else(|| AppError::NotFound {
                        resource: "mod".into(),
                        message: format!("mod {id:?} is not installed for game {game_id_upd:?}"),
                    })?;
                    if let Some(files) = updated_files.get(id) {
                        m.files = files.clone();
                    }
                    m.enabled = true;
                    m.status = ModStatus::Ok;
                    m.updated_at = now.clone();
                }
                cur_gs.vanilla_snapshot.clear();
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            let _ = stage.cleanup_async().await;
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.to_path_buf();
        let ids_cleanup = enabled_ids.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let dr = disabled_root(&gd_cleanup);
            for id in ids_cleanup {
                let mod_dir = dr.join(id);
                prune_empty_subtree(&mod_dir);
            }
            let _ = fs::remove_dir(&dr);
        })
        .await;

        let _ = stage.cleanup_async().await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, op_label, "done", 100.0, "Enable complete");
        Ok(enabled_ids)
    }

    pub async fn update_mod(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<()> {
        validate_mod_id_segment(mod_id)?;
        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;
        self.update_mod_locked(cat, game_id, mod_id, &token, None)
            .await
    }

    async fn update_mod_locked(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<()> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let existing = gs
            .mods
            .get(mod_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
            })?;

        let cm = find_catalog_mod(cat, game_id, mod_id)?;
        if cm.unsupported_strategy {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} uses unsupported install strategy {:?}",
                    cm.id, cm.install.install_type
                ),
                details: None,
            });
        }
        if cm.requires_app_update {
            let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
            return Err(AppError::Validation {
                message: format!("mod {:?} requires Rainstaller >= {min}", cm.id),
                details: None,
            });
        }

        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;
        let now = now_rfc3339();

        if !existing.enabled {
            // Disabled mod: stage new archive + update manifest only (do not auto-install/enable new deps).
            let stage = StageDir::create_cancellable(
                game_dir.clone(),
                self.next_stage_op_id("update", mod_id),
                &op_token,
            )
            .await?;
            let extract_dir = stage.path().join("extract").join(mod_id);
            let staged = match self
                .download_and_extract(game_id, &cm, stage.path(), &extract_dir, &op_token)
                .await
            {
                Ok(files) => files,
                Err(err) => {
                    let _ = stage.cleanup_async().await;
                    self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                    return Err(err);
                }
            };

            let prev_by_key: HashMap<String, DeployedFile> = existing
                .files
                .iter()
                .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                .collect();
            let mut new_files: Vec<DeployedFile> = staged
                .into_iter()
                .map(|sf| {
                    let key = normalize_path_key(&sf.rel_path);
                    let has_backup = gs.backups.contains_key(&key);
                    let preserved_on_disable = prev_by_key
                        .get(&key)
                        .is_some_and(|p| sf.preserve && p.preserved_on_disable);
                    DeployedFile {
                        rel_path: sf.rel_path,
                        sha256: sf.sha256,
                        size: sf.size,
                        backed_up: has_backup,
                        preserve: sf.preserve,
                        preserved_on_disable,
                    }
                })
                .collect();

            let mod_disabled_dir = disabled_mod_dir(&game_dir, mod_id);
            let old_disabled_stash = stage.path().join("old-disabled");
            let new_disabled_stash = stage.path().join("new-disabled");
            let game_dir_swap = game_dir.clone();

            let swap_res = run_blocking_cancellable(&op_token, move |tok| {
                if tok.is_cancelled() {
                    return Err(AppError::Cancelled);
                }
                for f in &mut new_files {
                    if tok.is_cancelled() {
                        return Err(AppError::Cancelled);
                    }
                    if f.preserve && f.preserved_on_disable {
                        let dst = join_rel_path(&game_dir_swap, &f.rel_path)?;
                        if !is_regular_file(&dst)? {
                            f.preserved_on_disable = false;
                        }
                    }
                }
                let mut txn = DeployTxn::new();
                let had_old = mod_disabled_dir.exists();
                if had_old {
                    rename_same_volume_sync(&mod_disabled_dir, &old_disabled_stash)?;
                    let old_back = old_disabled_stash.clone();
                    let target_back = mod_disabled_dir.clone();
                    txn.push(move || {
                        let _ = rename_same_volume_sync(&old_back, &target_back);
                    });
                }
                if let Some(parent) = mod_disabled_dir.parent() {
                    fs::create_dir_all(parent).map_err(|e| map_io_error(e, parent))?;
                }
                if let Err(err) = rename_same_volume_sync(&extract_dir, &mod_disabled_dir) {
                    txn.rollback();
                    return Err(err);
                }
                let target_undo = mod_disabled_dir.clone();
                let new_stash = new_disabled_stash.clone();
                txn.push(move || {
                    let _ = rename_same_volume_sync(&target_undo, &new_stash);
                });
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                Ok((txn, new_files))
            })
            .await;

            let (txn, new_files) = match swap_res {
                Ok(t) => t,
                Err(err) => {
                    let _ = stage.cleanup_async().await;
                    self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
                    return Err(err);
                }
            };

            let game_id_upd = game_id.to_string();
            let mod_id_upd = mod_id.to_string();
            let cm_name = cm.name.clone();
            let cm_ver = cm.version.clone();
            let cm_role = cm.role.clone().unwrap_or_default();
            let cm_req = cm.requires.clone();
            let cm_conflicts = cm.conflicts.clone();
            let update_res =
                self.state_store
                    .update(move |cur| {
                        let cur_gs = cur.ensure_game(&game_id_upd);
                        let m = cur_gs.mods.get_mut(&mod_id_upd).ok_or_else(|| {
                            AppError::NotFound {
                                resource: "mod".into(),
                                message: format!(
                                    "mod {mod_id_upd:?} is not installed for game {game_id_upd:?}"
                                ),
                            }
                        })?;
                        m.name = cm_name;
                        m.version = cm_ver;
                        m.role = cm_role;
                        m.requires = cm_req;
                        m.conflicts = cm_conflicts;
                        m.files = new_files;
                        m.status = ModStatus::Ok;
                        m.updated_at = now;
                        Ok(())
                    })
                    .await;

            if let Err(err) = update_res {
                let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
                return Err(err);
            }

            txn.commit();
            let _ = stage.cleanup_async().await;
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
            self.emit_op(game_id, mod_id, "done", 100.0, "Update complete");
            return Ok(());
        }

        // Enabled mod update: resolve newly required missing/disabled deps and validate conflicts atomically.
        let topo_mods = build_install_plan(cat, game_id, mod_id)?;
        let dep_mods = &topo_mods[..topo_mods.len().saturating_sub(1)];
        let mut enabling_ids: Vec<String> = dep_mods
            .iter()
            .filter(|dep| !gs.mods.get(&dep.id).is_some_and(|m| m.enabled))
            .map(|dep| dep.id.clone())
            .collect();
        enabling_ids.push(cm.id.clone());
        let mut ignore_stale: HashSet<&str> = ignore_stale_installed
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default();
        ignore_stale.insert(mod_id);
        check_mod_conflicts(
            Some(cat),
            &gs,
            game_id,
            mod_id,
            &enabling_ids,
            Some(&ignore_stale),
        )?;

        let mut stages: Vec<StageDir> = Vec::new();
        let mut combined_plan: Vec<PlannedMod> = Vec::new();
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        ignore_mod_ids.insert(mod_id.to_string());
        let mut reenabled_ids: Vec<String> = Vec::new();

        for dep in dep_mods {
            match self
                .stage_mod_for_enable(
                    game_id,
                    &game_dir,
                    &gs,
                    dep,
                    "update-dep",
                    &op_token,
                    &mut stages,
                    &mut ignore_mod_ids,
                    &mut reenabled_ids,
                )
                .await
            {
                Ok(Some(planned)) => combined_plan.push(planned),
                Ok(None) => {}
                Err(err) => {
                    cleanup_stages(stages).await;
                    if !matches!(err, AppError::Cancelled) {
                        self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                    }
                    return Err(err);
                }
            }
        }

        // Stage the target mod's new version inside <GameDir>/.rainstaller/tmp/ before touching live files.
        let target_stage = match StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id("update", mod_id),
            &op_token,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                cleanup_stages(stages).await;
                return Err(err);
            }
        };
        let snap_dir = target_stage.path().join("snaps");
        let old_only_dir = target_stage.path().join("old-only");
        let extract_dir = target_stage.path().join("extract").join(mod_id);
        let staged = match self
            .download_and_extract(game_id, &cm, target_stage.path(), &extract_dir, &op_token)
            .await
        {
            Ok(files) => files,
            Err(err) => {
                let _ = target_stage.cleanup_async().await;
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };
        stages.push(target_stage);

        let new_specs: Vec<FileSpec> = staged
            .into_iter()
            .map(|sf| FileSpec {
                rel_path: sf.rel_path,
                sha256: sf.sha256,
                size: sf.size,
                preserve: sf.preserve,
            })
            .collect();
        let new_key_set: HashSet<String> = new_specs
            .iter()
            .map(|f| normalize_path_key(&f.rel_path))
            .collect();

        combined_plan.push(PlannedMod {
            id: mod_id.to_string(),
            name: cm.name.clone(),
            version: cm.version.clone(),
            role: cm.role.clone().unwrap_or_default(),
            requires: cm.requires.clone(),
            conflicts: cm.conflicts.clone(),
            files: new_specs,
            prev_files: HashMap::new(),
            is_reenable: true,
            existing: None,
            source: ModSource::Stage(extract_dir),
        });
        if let Err(err) = check_collisions(&gs, &combined_plan, &ignore_mod_ids) {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }
        let target_plan = combined_plan.pop().expect("target mod in plan");
        let dep_plan = combined_plan;

        self.emit_op(
            game_id,
            mod_id,
            "updating",
            50.0,
            format!("Updating {mod_id} to {}", cm.version),
        );

        let game_dir_bg = game_dir.clone();
        let gs_bg = gs.clone();
        let existing_files = existing.files.clone();
        let mod_id_owned = mod_id.to_string();
        let game_id_bg = game_id.to_string();
        let now_bg = now.clone();

        let block_res = run_blocking_cancellable(&op_token, move |tok| {
            let mut prev_files: HashMap<String, DeployedFile> = HashMap::new();
            let mut old_only_files: Vec<DeployedFile> = Vec::new();
            for f in &existing_files {
                if tok.is_cancelled() {
                    return Err(AppError::Cancelled);
                }
                let key = normalize_path_key(&f.rel_path);
                let mut pf = f.clone();
                pf.preserved_on_disable = false;
                if new_key_set.contains(&key) && f.preserve {
                    let dst = join_rel_path(&game_dir_bg, &f.rel_path)?;
                    if is_regular_file(&dst)? {
                        let (cur_sha, _) = hash_file_sync(&dst, &tok)?;
                        if is_user_modified(&cur_sha, &f.sha256, gs_bg.backups.get(&key)) {
                            pf.preserved_on_disable = true;
                        }
                    }
                }
                prev_files.insert(key.clone(), pf);
                if !new_key_set.contains(&key) {
                    old_only_files.push(f.clone());
                }
            }

            let dep_plan_keys: HashSet<String> = dep_plan
                .iter()
                .flat_map(|pm| pm.files.iter().map(|f| normalize_path_key(&f.rel_path)))
                .collect();

            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();

            // Snapshot-remove unbacked-up files handed off from v1 to a newly required dep
            // so deploying the dep does not record v1's file as a vanilla backup.
            for f in &old_only_files {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let key = normalize_path_key(&f.rel_path);
                if dep_plan_keys.contains(&key) && !gs_bg.backups.contains_key(&key) {
                    let dst = match join_rel_path(&game_dir_bg, &f.rel_path) {
                        Ok(p) => p,
                        Err(err) => {
                            txn.rollback();
                            return Err(err);
                        }
                    };
                    if matches!(is_regular_file(&dst), Ok(true)) {
                        let snap_path = match alloc_snap_path(&old_only_dir) {
                            Ok(p) => p,
                            Err(err) => {
                                txn.rollback();
                                return Err(err);
                            }
                        };
                        if let Err(err) = copy_file_atomic_sync(&dst, &snap_path, &tok) {
                            txn.rollback();
                            return Err(err);
                        }
                        if let Err(err) = fs::remove_file(&dst).map_err(|e| map_io_error(e, &dst)) {
                            let _ = fs::remove_file(&snap_path);
                            txn.rollback();
                            return Err(err);
                        }
                        let dst_undo = dst.clone();
                        let snap_undo = snap_path.clone();
                        txn.push(move || {
                            if let Some(parent) = dst_undo.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            let _ = rename_same_volume_sync(&snap_undo, &dst_undo);
                        });
                    }
                }
            }

            let mut dep_deployed_keys: HashSet<String> = HashSet::new();
            let mut deployed_dep_mods: Vec<InstalledMod> = Vec::with_capacity(dep_plan.len());
            for pm in dep_plan {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let dep_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &gs_bg.backups,
                    &mut pending_backups,
                    pm.is_reenable,
                    false,
                    &tok,
                ) {
                    Ok(files) => files,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                for df in &dep_files {
                    dep_deployed_keys.insert(normalize_path_key(&df.rel_path));
                }
                let installed_at = pm
                    .existing
                    .as_ref()
                    .filter(|m| !m.installed_at.is_empty())
                    .map(|m| m.installed_at.clone())
                    .unwrap_or_else(|| now_bg.clone());
                deployed_dep_mods.push(InstalledMod {
                    id: pm.id,
                    game_id: game_id_bg.clone(),
                    name: pm.name,
                    version: pm.version,
                    role: pm.role,
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: pm.requires,
                    conflicts: pm.conflicts,
                    installed_at,
                    updated_at: now_bg.clone(),
                    files: dep_files,
                });
            }

            let deployed_files = match deploy_mod_files_blocking(
                &mut txn,
                &game_dir_bg,
                &snap_dir,
                &target_plan.source,
                &target_plan.files,
                &prev_files,
                &gs_bg.backups,
                &mut pending_backups,
                true,
                true,
                &tok,
            ) {
                Ok(files) => files,
                Err(err) => {
                    txn.rollback();
                    return Err(err);
                }
            };

            old_only_files
                .retain(|f| !dep_deployed_keys.contains(&normalize_path_key(&f.rel_path)));
            let mut deleted_backup_keys = Vec::new();
            let mut deleted_backup_paths = Vec::new();
            if !old_only_files.is_empty() {
                let mut exclude_self = HashSet::new();
                exclude_self.insert(mod_id_owned);
                match remove_files_with_snapshot_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &old_only_dir,
                    &old_only_files,
                    &gs_bg,
                    &exclude_self,
                    false,
                    &tok,
                ) {
                    Ok(out) => {
                        deleted_backup_keys = out.deleted_backup_keys;
                        deleted_backup_paths = out.deleted_backup_paths;
                    }
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                }
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((
                txn,
                deployed_dep_mods,
                deployed_files,
                pending_backups,
                deleted_backup_keys,
                deleted_backup_paths,
            ))
        })
        .await;

        let (
            txn,
            deployed_dep_mods,
            deployed_files,
            pending_backups,
            deleted_backup_keys,
            deleted_backup_paths,
        ) = match block_res {
            Ok(v) => v,
            Err(err) => {
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 50.0, err.to_string());
                return Err(err);
            }
        };

        let game_id_upd = game_id.to_string();
        let mod_id_upd = mod_id.to_string();
        let cm_name = cm.name.clone();
        let cm_ver = cm.version.clone();
        let cm_role = cm.role.clone().unwrap_or_default();
        let cm_req = cm.requires.clone();
        let cm_conflicts = cm.conflicts.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                if !cur_gs.mods.contains_key(&mod_id_upd) {
                    return Err(AppError::NotFound {
                        resource: "mod".into(),
                        message: format!(
                            "mod {mod_id_upd:?} is not installed for game {game_id_upd:?}"
                        ),
                    });
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                let had_new_deps = !deployed_dep_mods.is_empty();
                for dep_mod in deployed_dep_mods {
                    cur_gs.mods.insert(dep_mod.id.clone(), dep_mod);
                }
                if had_new_deps {
                    cur_gs.vanilla_snapshot.clear();
                }
                let m = cur_gs
                    .mods
                    .get_mut(&mod_id_upd)
                    .expect("checked mod exists");
                m.name = cm_name;
                m.version = cm_ver;
                m.role = cm_role;
                m.requires = cm_req;
                m.conflicts = cm_conflicts;
                m.files = deployed_files;
                m.status = ModStatus::Ok;
                m.updated_at = now;
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for bak in deleted_backup_paths {
                let _ = fs::remove_file(&bak);
            }
            let _ = fs::remove_dir(backups_dir(&gd_cleanup));
            if !reenabled_ids.is_empty() {
                let dr = disabled_root(&gd_cleanup);
                for id in reenabled_ids {
                    let mod_dir = dr.join(id);
                    let _ = fs::remove_dir_all(&mod_dir);
                }
                let _ = fs::remove_dir(&dr);
            }
        })
        .await;

        cleanup_stages(stages).await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Update complete");
        Ok(())
    }

    pub async fn update_all(
        &self,
        cat: &Catalog,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<UpdateAllResult> {
        if token.is_cancelled() {
            return Ok(UpdateAllResult {
                updated: Vec::new(),
                failed: BTreeMap::new(),
                cancelled: true,
            });
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let cat_by_id: HashMap<String, &Mod> = cat
            .mods
            .iter()
            .filter(|m| m.game_id == game_id)
            .map(|m| (m.id.clone(), m))
            .collect();

        // Exact string inequality (NOT SemVer).
        let candidates: HashSet<String> = gs
            .mods
            .iter()
            .filter_map(|(id, installed)| {
                let cm = cat_by_id.get(id)?;
                if cm.version != installed.version {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();

        let order = sort_mods_topo(&cat_by_id, &candidates)?;
        for id in &order {
            validate_mod_id_segment(id)?;
        }
        let mut res = UpdateAllResult {
            updated: Vec::with_capacity(order.len()),
            failed: BTreeMap::new(),
            cancelled: false,
        };

        for id in order {
            if token.is_cancelled() {
                res.cancelled = true;
                return Ok(res);
            }
            match self
                .update_mod_locked(cat, game_id, &id, &token, None)
                .await
            {
                Ok(()) => res.updated.push(id),
                Err(AppError::Cancelled) => {
                    res.cancelled = true;
                    return Ok(res);
                }
                Err(err) => {
                    res.failed.insert(id, err.to_string());
                }
            }
        }

        Ok(res)
    }

    pub async fn apply_loadout(
        &self,
        cat: &Catalog,
        plan: &LoadoutPlan,
        token: CancellationToken,
    ) -> Result<LoadoutApplyResult> {
        // Pre-flight blocker validation before touching locks, disk, or state.
        if !plan.game_in_catalog {
            return Err(AppError::NotFound {
                resource: "game".into(),
                message: format!("game {:?} not found in catalog", plan.game_id),
            });
        }
        if plan.target_mod_ids.is_empty() {
            return Err(AppError::Validation {
                message: "loadout contains no catalog mods for this game".into(),
                details: None,
            });
        }
        if let Some(pair) = plan.internal_conflicts.first() {
            return Err(AppError::ModConflict {
                mod_id: pair.mod_a.clone(),
                conflict_ids: vec![pair.mod_b.clone()],
            });
        }
        if !plan.unsupported_targets.is_empty() {
            let summary = plan
                .unsupported_targets
                .iter()
                .map(|u| format!("{}: {}", u.mod_id, u.reason))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(AppError::Validation {
                message: format!("loadout contains unsupported target mod(s): {summary}"),
                details: None,
            });
        }
        for id in &plan.target_mod_ids {
            validate_mod_id_segment(id)?;
        }
        for item in &plan.disable {
            validate_mod_id_segment(&item.mod_id)?;
        }
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(&plan.game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(&plan.game_id).cloned().unwrap_or_default();

        let game = find_catalog_game(cat, &plan.game_id)?;
        let game_dir = self.resolve_game_dir(&cfg, &gs, game).await?;

        if let Some(prev) = gs.deployed_root.as_deref()
            && Self::has_enabled_mods(&gs)
            && !same_path_cmp(prev, &game_dir)
        {
            return Err(AppError::EnabledModsExist {
                game_id: plan.game_id.clone(),
                deployed_root: prev.to_path_buf(),
                target_root: game_dir,
            });
        }

        // Verify all target mods still exist and remain supported in the current catalog
        // before disabling any mods or mutating state.
        let cat_mods_by_id: HashMap<&str, &Mod> =
            cat.mods.iter().map(|m| (m.id.as_str(), m)).collect();
        let mut target_id_set: HashSet<&str> = HashSet::with_capacity(plan.target_mod_ids.len());
        let mut target_mods: Vec<&Mod> = Vec::with_capacity(plan.target_mod_ids.len());
        for id in &plan.target_mod_ids {
            if !target_id_set.insert(id.as_str()) {
                continue;
            }
            let cm =
                cat_mods_by_id
                    .get(id.as_str())
                    .copied()
                    .ok_or_else(|| AppError::NotFound {
                        resource: "mod".into(),
                        message: format!("mod {id:?} not found in catalog"),
                    })?;
            if cm.game_id != plan.game_id {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} belongs to game {:?}, not {:?}",
                        cm.id, cm.game_id, plan.game_id
                    ),
                    details: None,
                });
            }
            if cm.unsupported_strategy {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} uses unsupported install strategy {}",
                        cm.id, cm.install.install_type
                    ),
                    details: None,
                });
            }
            if cm.requires_app_update {
                let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
                return Err(AppError::Validation {
                    message: format!("mod {:?} requires Rainstaller >= {min}", cm.id),
                    details: None,
                });
            }
            target_mods.push(cm);
        }

        // Re-validate live catalog internal conflicts among targets before Phase (a) mutates state.
        let mut conflicts = crate::loadout::build_catalog_conflicts(cat, &plan.game_id);
        for cm in &target_mods {
            if let Some(peers) = conflicts.get(cm.id.as_str()) {
                let colliding: Vec<String> = peers
                    .iter()
                    .copied()
                    .filter(|peer| target_id_set.contains(peer))
                    .map(str::to_string)
                    .collect();
                if !colliding.is_empty() {
                    return Err(AppError::ModConflict {
                        mod_id: cm.id.clone(),
                        conflict_ids: colliding,
                    });
                }
            }
        }

        // Deduplicate disables preserving order, filtered to mods currently installed and enabled.
        let mut seen_disables: HashSet<&str> = HashSet::with_capacity(plan.disable.len());
        let disable_order: Vec<String> = plan
            .disable
            .iter()
            .filter(|item| {
                seen_disables.insert(item.mod_id.as_str())
                    && gs.mods.get(&item.mod_id).is_some_and(|m| m.enabled)
            })
            .map(|item| item.mod_id.clone())
            .collect();
        let disable_set: HashSet<&str> = disable_order.iter().map(String::as_str).collect();

        // Re-check currently enabled non-target extras not scheduled for disable against targets
        // so stale plans cannot fail mid-apply after Phase (a) already mutated state.
        crate::loadout::extend_installed_conflicts(&mut conflicts, &gs, &target_id_set);
        let mut enabled_kept_extras: Vec<&str> = gs
            .mods
            .iter()
            .filter(|(id, m)| {
                m.enabled
                    && !target_id_set.contains(id.as_str())
                    && !disable_set.contains(id.as_str())
            })
            .map(|(id, _)| id.as_str())
            .collect();
        enabled_kept_extras.sort_unstable();
        for extra_id in enabled_kept_extras {
            if let Some(peers) = conflicts.get(extra_id)
                && let Some(&target_id) = peers.iter().find(|peer| target_id_set.contains(**peer))
            {
                return Err(AppError::ModConflict {
                    mod_id: target_id.to_string(),
                    conflict_ids: vec![extra_id.to_string()],
                });
            }
        }

        if plan.change_count() == 0 {
            self.emit_loadout_progress(
                &plan.game_id,
                0,
                0,
                None,
                "done",
                "Loadout already matches",
            );
            return Ok(LoadoutApplyResult::default());
        }

        let pending_targets = target_mods
            .iter()
            .filter(|cm| match gs.mods.get(&cm.id) {
                None => true,
                Some(ex) => ex.version != cm.version || !ex.enabled,
            })
            .count();

        if disable_order.is_empty() && pending_targets == 0 {
            self.emit_loadout_progress(
                &plan.game_id,
                0,
                0,
                None,
                "done",
                "Loadout already matches",
            );
            return Ok(LoadoutApplyResult::default());
        }

        let total = usize::from(!disable_order.is_empty()) + pending_targets;
        let mut step = 0usize;
        let mut active_mod_id: Option<String> = None;
        let mut changed = false;
        let mut result = LoadoutApplyResult::default();

        let run_res = self
            .apply_loadout_steps(
                cat,
                plan,
                &cfg,
                &gs,
                &game_dir,
                disable_order,
                &target_mods,
                &target_id_set,
                total,
                &mut step,
                &mut active_mod_id,
                &mut changed,
                &mut result,
                &token,
            )
            .await;

        if changed {
            if run_res.is_ok() {
                self.clear_vanilla_snapshot_if_needed(&plan.game_id).await?;
            } else {
                let _ = self.clear_vanilla_snapshot_if_needed(&plan.game_id).await;
            }
        }

        match run_res {
            Ok(()) => {
                self.emit_loadout_progress(
                    &plan.game_id,
                    total,
                    total,
                    None,
                    "done",
                    "Loadout applied",
                );
                Ok(result)
            }
            Err(err) => {
                let stage = if matches!(err, AppError::Cancelled) {
                    "cancelled"
                } else {
                    "error"
                };
                self.emit_loadout_progress(
                    &plan.game_id,
                    step,
                    total,
                    active_mod_id.as_deref(),
                    stage,
                    err.to_string(),
                );
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_loadout_steps(
        &self,
        cat: &Catalog,
        plan: &LoadoutPlan,
        cfg: &Config,
        initial_gs: &GameState,
        game_dir: &Path,
        disable_order: Vec<String>,
        target_mods: &[&Mod],
        target_id_set: &HashSet<&str>,
        total: usize,
        step: &mut usize,
        active_mod_id: &mut Option<String>,
        changed: &mut bool,
        result: &mut LoadoutApplyResult,
        token: &CancellationToken,
    ) -> Result<()> {
        // Phase (a): disable scheduled mods in reverse topological order (never uninstall).
        if !disable_order.is_empty() {
            if token.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            *step += 1;
            *active_mod_id = None;
            self.emit_loadout_progress(
                &plan.game_id,
                *step,
                total,
                None,
                "disabling",
                format!("Disabling {} mod(s)", disable_order.len()),
            );
            let disabled = self
                .disable_order_locked(
                    &plan.game_id,
                    &plan.game_id,
                    "loadout-disable",
                    cfg,
                    initial_gs,
                    disable_order,
                    None,
                    token,
                )
                .await?;
            if !disabled.is_empty() {
                *changed = true;
                result.disabled = disabled;
            }
        }

        // Phase (b): walk target mods in topological dependency order, reloading state only after mutations.
        let mut cur_gs = if result.disabled.is_empty() {
            initial_gs.clone()
        } else {
            self.state_store
                .load()
                .await?
                .games
                .remove(&plan.game_id)
                .unwrap_or_default()
        };
        for &cm in target_mods {
            *active_mod_id = Some(cm.id.clone());
            if token.is_cancelled() {
                return Err(AppError::Cancelled);
            }

            match cur_gs.mods.get(&cm.id).cloned() {
                None => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "installing",
                        format!("Installing {}", cm.name),
                    );
                    let inst = self
                        .install_mod_locked(cat, &plan.game_id, &cm.id, token, Some(target_id_set))
                        .await?;
                    if !inst.installed.is_empty() {
                        *changed = true;
                    }
                    for id in inst.installed {
                        if !result.installed.contains(&id) {
                            result.installed.push(id);
                        }
                    }
                    result.notices.extend(inst.notices);
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();
                }
                Some(ex) if ex.version != cm.version => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "updating",
                        format!("Updating {} to {}", cm.name, cm.version),
                    );
                    self.update_mod_locked(cat, &plan.game_id, &cm.id, token, Some(target_id_set))
                        .await?;
                    *changed = true;
                    result.updated.push(cm.id.clone());
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();

                    // update_mod_locked updates a disabled mod's payload in place; enable it now.
                    if !ex.enabled {
                        self.enable_order_locked(
                            Some(cat),
                            &plan.game_id,
                            &cm.id,
                            "loadout-enable",
                            &cur_gs,
                            game_dir,
                            std::slice::from_ref(&cm.id),
                            token,
                            Some(target_id_set),
                        )
                        .await?;
                        cur_gs = self
                            .state_store
                            .load()
                            .await?
                            .games
                            .remove(&plan.game_id)
                            .unwrap_or_default();
                    }
                }
                Some(ex) if !ex.enabled => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "enabling",
                        format!("Enabling {}", cm.name),
                    );
                    self.enable_order_locked(
                        Some(cat),
                        &plan.game_id,
                        &cm.id,
                        "loadout-enable",
                        &cur_gs,
                        game_dir,
                        std::slice::from_ref(&cm.id),
                        token,
                        Some(target_id_set),
                    )
                    .await?;
                    *changed = true;
                    result.enabled.push(cm.id.clone());
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();
                }
                Some(_) => {}
            }
        }

        Ok(())
    }

    pub async fn uninstall_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        remove_modified_configs: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        if !gs.mods.contains_key(mod_id) {
            return Err(AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
            });
        }

        let dependents = find_dependents(&gs, mod_id, false);
        if !dependents.is_empty() && !cascade {
            return Err(AppError::Dependents {
                mod_id: mod_id.to_string(),
                dependents,
            });
        }

        let mut order = dependents;
        order.push(mod_id.to_string());
        let order_set: HashSet<String> = order.iter().cloned().collect();

        let existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id).await?;

        let stage = match &existing_dir {
            Some(gd) => Some(
                StageDir::create_cancellable(
                    gd.clone(),
                    self.next_stage_op_id("uninstall", mod_id),
                    &op_token,
                )
                .await?,
            ),
            None => None,
        };

        self.emit_op(
            game_id,
            mod_id,
            "uninstalling",
            0.0,
            format!("Uninstalling {mod_id}"),
        );

        let block_res = if let Some(ref gd) = existing_dir {
            let gd = gd.clone();
            let stage_path = stage
                .as_ref()
                .map(|s| s.path().to_path_buf())
                .unwrap_or_default();
            let gs_bg = gs.clone();
            let order_bg = order.clone();
            let order_set_bg = order_set.clone();
            Some(
                run_blocking_cancellable(&op_token, move |tok| {
                    let mut txn = DeployTxn::new();
                    let mut deleted_backup_keys = Vec::new();
                    let mut deleted_backup_paths = Vec::new();

                    for id in &order_bg {
                        if tok.is_cancelled() {
                            txn.rollback();
                            return Err(AppError::Cancelled);
                        }
                        let Some(m) = gs_bg.mods.get(id) else {
                            continue;
                        };
                        validate_mod_id_segment(id)?;

                        if m.enabled {
                            let snap_dir = stage_path.join("removed").join(id);
                            match remove_files_with_snapshot_blocking(
                                &mut txn,
                                &gd,
                                &snap_dir,
                                &m.files,
                                &gs_bg,
                                &order_set_bg,
                                remove_modified_configs,
                                &tok,
                            ) {
                                Ok(out) => {
                                    deleted_backup_keys.extend(out.deleted_backup_keys);
                                    deleted_backup_paths.extend(out.deleted_backup_paths);
                                }
                                Err(err) => {
                                    txn.rollback();
                                    return Err(err);
                                }
                            }
                        } else {
                            let mod_disabled_dir = disabled_mod_dir(&gd, id);
                            if mod_disabled_dir.exists() {
                                let dst_stash = stage_path.join("disabled-removed").join(id);
                                if let Some(parent) = dst_stash.parent() {
                                    fs::create_dir_all(parent)
                                        .map_err(|e| map_io_error(e, parent))?;
                                }
                                if let Err(err) =
                                    rename_same_volume_sync(&mod_disabled_dir, &dst_stash)
                                {
                                    txn.rollback();
                                    return Err(err);
                                }
                                let src_back = mod_disabled_dir;
                                let stash_back = dst_stash;
                                txn.push(move || {
                                    if let Some(parent) = src_back.parent() {
                                        let _ = fs::create_dir_all(parent);
                                    }
                                    let _ = rename_same_volume_sync(&stash_back, &src_back);
                                });
                            }

                            if remove_modified_configs {
                                let preserved: Vec<DeployedFile> = m
                                    .files
                                    .iter()
                                    .filter(|f| f.preserve && f.preserved_on_disable)
                                    .cloned()
                                    .collect();
                                if !preserved.is_empty() {
                                    let snap_dir = stage_path.join("preserved-removed").join(id);
                                    match remove_files_with_snapshot_blocking(
                                        &mut txn,
                                        &gd,
                                        &snap_dir,
                                        &preserved,
                                        &gs_bg,
                                        &order_set_bg,
                                        true,
                                        &tok,
                                    ) {
                                        Ok(out) => {
                                            deleted_backup_keys.extend(out.deleted_backup_keys);
                                            deleted_backup_paths.extend(out.deleted_backup_paths);
                                        }
                                        Err(err) => {
                                            txn.rollback();
                                            return Err(err);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if tok.is_cancelled() {
                        txn.rollback();
                        return Err(AppError::Cancelled);
                    }

                    Ok((txn, deleted_backup_keys, deleted_backup_paths))
                })
                .await,
            )
        } else {
            None
        };

        let (txn, deleted_backup_keys, deleted_backup_paths) = match block_res {
            Some(Ok(val)) => (Some(val.0), val.1, val.2),
            Some(Err(err)) => {
                if let Some(s) = stage {
                    let _ = s.cleanup_async().await;
                }
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
            None => (
                None,
                collect_unshared_backup_keys(&gs, &order, &order_set),
                Vec::new(),
            ),
        };

        let game_id_upd = game_id.to_string();
        let order_upd = order.clone();
        let order_set_upd = order_set.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                for id in &order_upd {
                    cur_gs.mods.remove(id);
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                cur_gs
                    .vanilla_snapshot
                    .retain(|id| !order_set_upd.contains(id));
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            if let Some(txn) = txn {
                let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            }
            if let Some(s) = stage {
                let _ = s.cleanup_async().await;
            }
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        if let Some(txn) = txn {
            txn.commit();
        }
        if let Some(s) = stage {
            let _ = s.cleanup_async().await;
        }
        if let Some(gd) = existing_dir {
            let _ = tokio::task::spawn_blocking(move || {
                for bak in deleted_backup_paths {
                    let _ = fs::remove_file(&bak);
                }
                prune_empty_rainstaller_dirs(&gd);
            })
            .await;
        }

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Uninstall complete");
        Ok(order)
    }

    /// Sets the configured game folder override for `game_id`.
    /// Rejects switching when enabled mods exist and the existing deployed folder is still on disk.
    /// When the old folder is missing, clears tracked mods and backups and returns the cleared mod IDs.
    pub async fn set_game_folder(&self, game_id: &str, path: PathBuf) -> Result<Vec<String>> {
        if game_id.trim().is_empty() {
            return Err(AppError::InvalidInput("game id must not be empty".into()));
        }
        if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) {
            return Err(AppError::InvalidInput(
                "game folder path must not be empty".into(),
            ));
        }
        if !path.is_absolute() {
            return Err(AppError::InvalidInput(format!(
                "game folder path must be absolute: {}",
                path.display()
            )));
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let check_path = path.clone();
        let game_id_owned = game_id.to_string();
        tokio::task::spawn_blocking(move || {
            let meta = fs::metadata(&check_path).map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    AppError::GameExeMissing {
                        game_id: game_id_owned.clone(),
                        path: check_path.clone(),
                        executable: String::new(),
                    }
                } else {
                    map_io_error(err, &check_path)
                }
            })?;
            if !meta.is_dir() {
                return Err(AppError::GameExeMissing {
                    game_id: game_id_owned,
                    path: check_path,
                    executable: String::new(),
                });
            }
            Ok(())
        })
        .await??;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let differs_or_unset = gs
            .deployed_root
            .as_deref()
            .is_none_or(|prev| !same_path_cmp(prev, &path));
        let has_existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id)
            .await?
            .is_some();

        if Self::has_enabled_mods(&gs) && differs_or_unset && has_existing_dir {
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: gs.deployed_root.clone().unwrap_or_default(),
                target_root: path,
            });
        }

        let clear_orphans = differs_or_unset
            && !has_existing_dir
            && (!gs.mods.is_empty() || !gs.backups.is_empty());
        let cleared_mods: Vec<String> = if clear_orphans {
            gs.mods.keys().cloned().collect()
        } else {
            Vec::new()
        };

        let mut folders = BTreeMap::new();
        folders.insert(game_id.to_string(), Some(path.clone()));
        self.cfg_store
            .update(ConfigPatch {
                game_folders: Some(folders),
                ..ConfigPatch::default()
            })
            .await?;

        if clear_orphans || !Self::has_enabled_mods(&gs) {
            let gid = game_id.to_string();
            let p = path;
            self.state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&gid);
                    if clear_orphans {
                        cur_gs.mods.clear();
                        cur_gs.backups.clear();
                    }
                    if differs_or_unset {
                        cur_gs.vanilla_snapshot.clear();
                    }
                    cur_gs.deployed_root = Some(p);
                    Ok(())
                })
                .await?;
        }

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        Ok(cleared_mods)
    }

    pub async fn reset_game_folder(&self, game_id: &str) -> Result<Vec<String>> {
        if game_id.trim().is_empty() {
            return Err(AppError::InvalidInput("game id must not be empty".into()));
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let has_existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id)
            .await?
            .is_some();

        if Self::has_enabled_mods(&gs) && has_existing_dir {
            let deployed = gs.deployed_root.unwrap_or_default();
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: deployed,
                target_root: PathBuf::new(),
            });
        }

        let clear_orphans = !has_existing_dir && (!gs.mods.is_empty() || !gs.backups.is_empty());
        let cleared_mods: Vec<String> = if clear_orphans {
            gs.mods.keys().cloned().collect()
        } else {
            Vec::new()
        };

        let mut folders = BTreeMap::new();
        folders.insert(game_id.to_string(), None);
        self.cfg_store
            .update(ConfigPatch {
                game_folders: Some(folders),
                ..ConfigPatch::default()
            })
            .await?;

        let gid = game_id.to_string();
        self.state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&gid);
                if clear_orphans {
                    cur_gs.mods.clear();
                    cur_gs.backups.clear();
                }
                cur_gs.vanilla_snapshot.clear();
                cur_gs.deployed_root = None;
                Ok(())
            })
            .await?;

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        Ok(cleared_mods)
    }

    // ---- Internal async helpers ----

    async fn resolve_game_dir(&self, cfg: &Config, gs: &GameState, game: &Game) -> Result<PathBuf> {
        let mut game_dir = cfg
            .game_folders
            .get(&game.id)
            .filter(|p| !p.as_os_str().is_empty())
            .cloned();

        if game_dir.is_none()
            && let Ok(res) = self.steam_det.detect_game(&game.detect).await
            && let Some(p) = res.path.filter(|p| !p.as_os_str().is_empty())
        {
            game_dir = Some(p);
        }

        if game_dir.is_none() {
            game_dir = gs
                .deployed_root
                .as_ref()
                .filter(|p| !p.as_os_str().is_empty())
                .cloned();
        }

        let game_dir = game_dir.unwrap_or_default();
        let dir_check = game_dir.clone();
        let exe = game.detect.executable.clone();
        let verified = if dir_check.as_os_str().is_empty() {
            false
        } else {
            tokio::task::spawn_blocking(move || verify_folder_sync(&dir_check, &exe)).await?
        };
        if !verified {
            return Err(AppError::GameExeMissing {
                game_id: game.id.clone(),
                path: game_dir,
                executable: game.detect.executable.clone(),
            });
        }
        Ok(game_dir)
    }

    pub(crate) async fn download_and_extract(
        &self,
        game_id: &str,
        cm: &Mod,
        stage_root: &Path,
        extract_dir: &Path,
        token: &CancellationToken,
    ) -> Result<Vec<StagedFile>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let dl_dir = stage_root.join("dl");
        let dl_dir_bg = dl_dir.clone();
        run_blocking_cancellable(token, move |_| {
            fs::create_dir_all(&dl_dir_bg).map_err(|e| map_io_error(e, &dl_dir_bg))
        })
        .await?;

        let dl_filename = if cm.install.install_type == "archive" {
            "payload.zip".to_string()
        } else if let Some(raw_ext) = Path::new(&cm.download.filename)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| is_safe_ext(s))
        {
            format!("payload.{raw_ext}")
        } else {
            "payload.bin".to_string()
        };
        let dl_path = dl_dir.join(dl_filename);

        self.emit_op(
            game_id,
            &cm.id,
            "downloading",
            0.0,
            format!("Downloading {}", cm.id),
        );

        let events_tx = self.events_tx.clone();
        let (_bytes, _sha) = self
            .downloader
            .download_mirrors(
                &cm.id,
                &cm.download.urls,
                &dl_path,
                cm.download.size_bytes,
                &cm.download.sha256,
                token,
                move |p| {
                    let _ = events_tx.send(CoreEvent::DownloadProgress(p));
                },
            )
            .await?;

        self.emit_op(
            game_id,
            &cm.id,
            "staging",
            0.0,
            format!("Staging {}", cm.id),
        );

        let opts = ExtractOptions::from(&cm.install);
        let limits = ExtractLimits::default();
        let staged = match cm.install.install_type.as_str() {
            "file" => {
                let default_name = if cm.download.filename.trim().is_empty() {
                    None
                } else {
                    Some(cm.download.filename.clone())
                };
                extract::stage_file(
                    dl_path.clone(),
                    extract_dir.to_path_buf(),
                    opts,
                    default_name,
                    limits,
                    token,
                )
                .await?
            }
            "archive" => {
                extract::stage_archive(
                    dl_path.clone(),
                    extract_dir.to_path_buf(),
                    opts,
                    limits,
                    token,
                )
                .await?
            }
            other => {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} uses unsupported install strategy {:?}",
                        cm.id, other
                    ),
                    details: None,
                });
            }
        };

        let _ = tokio::task::spawn_blocking(move || {
            let _ = fs::remove_file(&dl_path);
        })
        .await;

        Ok(staged)
    }
}

// ---- Blocking filesystem helpers ----

async fn cleanup_stages(stages: Vec<StageDir>) {
    for stage in stages {
        let _ = stage.cleanup_async().await;
    }
}

pub(crate) async fn run_blocking_cancellable<T, F>(token: &CancellationToken, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(CancellationToken) -> Result<T> + Send + 'static,
{
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }
    let token_bg = token.clone();
    let mut handle = tokio::task::spawn_blocking(move || f(token_bg));
    tokio::select! {
        biased;
        _ = token.cancelled() => {
            // Await the blocking task and drop its return value on a blocking thread
            // so any uncommitted DeployTxn rollback I/O never runs on the Tokio reactor.
            if let Ok(val) = handle.await {
                let _ = tokio::task::spawn_blocking(move || drop(val)).await;
            }
            Err(AppError::Cancelled)
        }
        res = &mut handle => res?,
    }
}

fn is_safe_ext(ext: &str) -> bool {
    !ext.is_empty()
        && ext.len() <= 15
        && ext
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn same_path_cmp(a: &Path, b: &Path) -> bool {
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

fn is_regular_file(path: &Path) -> Result<bool> {
    match fs::metadata(path) {
        Ok(meta) => Ok(meta.is_file()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(map_io_error(err, path)),
    }
}

fn rename_same_volume_sync(src: &Path, dst: &Path) -> Result<()> {
    fs::rename(src, dst).map_err(|err| map_io_error(err, dst))
}

fn hash_file_sync(path: &Path, token: &CancellationToken) -> Result<(String, u64)> {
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

fn copy_file_atomic_sync(src: &Path, dst: &Path, token: &CancellationToken) -> Result<()> {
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

fn alloc_snap_path(snap_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(snap_dir).map_err(|err| map_io_error(err, snap_dir))?;
    let seq = SNAP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(snap_dir.join(format!("snap-{seq}.bin")))
}

enum DisabledFileCheck {
    Complete,
    MissingPayload,
    MissingPreservedConfig(String),
}

fn check_disabled_files(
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

fn is_user_modified(cur_sha: &str, deployed_sha: &str, backup: Option<&BackupEntry>) -> bool {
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
fn deploy_mod_files_blocking(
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
fn stash_mod_files_blocking(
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
fn remove_files_with_snapshot_blocking(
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

pub(crate) fn prune_empty_dirs_sync(file_path: &Path, stop_root: &Path) {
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
fn prune_empty_subtree(dir: &Path) {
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

pub(crate) fn prune_empty_rainstaller_dirs(game_dir: &Path) {
    let rdir = rainstaller_dir(game_dir);
    let _ = fs::remove_dir(disabled_root(game_dir));
    let _ = fs::remove_dir(backups_dir(game_dir));
    let _ = fs::remove_dir(rdir.join("tmp"));
    let _ = fs::remove_dir(&rdir);
}

// ---- Planning & graph helpers ----

fn check_collisions(
    gs: &GameState,
    plan: &[PlannedMod],
    ignore_mod_ids: &HashSet<String>,
) -> Result<()> {
    let mut owners: HashMap<String, String> = HashMap::new();
    for (id, m) in &gs.mods {
        if !m.enabled || ignore_mod_ids.contains(id) {
            continue;
        }
        for f in &m.files {
            owners.insert(normalize_path_key(&f.rel_path), id.clone());
        }
    }

    for pm in plan {
        for f in &pm.files {
            let key = normalize_path_key(&f.rel_path);
            if let Some(owner) = owners.get(&key)
                && owner != &pm.id
            {
                return Err(AppError::Conflict {
                    mod_id: pm.id.clone(),
                    conflict_mod_id: owner.clone(),
                    path: f.rel_path.clone(),
                });
            }
            owners.insert(key, pm.id.clone());
        }
    }
    Ok(())
}

fn check_mod_conflicts(
    cat: Option<&Catalog>,
    gs: &GameState,
    game_id: &str,
    target_mod_id: &str,
    enabling_ids: &[String],
    ignore_stale_installed: Option<&HashSet<&str>>,
) -> Result<()> {
    let mut adj: HashMap<&str, HashSet<&str>> = HashMap::new();
    if let Some(c) = cat {
        for m in c.mods.iter().filter(|m| m.game_id == game_id) {
            for cid in &m.conflicts {
                adj.entry(m.id.as_str()).or_default().insert(cid.as_str());
                adj.entry(cid.as_str()).or_default().insert(m.id.as_str());
            }
        }
    }
    for m in gs.mods.values() {
        if ignore_stale_installed.is_some_and(|set| set.contains(m.id.as_str())) {
            continue;
        }
        for cid in &m.conflicts {
            adj.entry(m.id.as_str()).or_default().insert(cid.as_str());
            adj.entry(cid.as_str()).or_default().insert(m.id.as_str());
        }
    }

    let mut active: HashSet<&str> = gs
        .mods
        .iter()
        .filter(|(_, m)| m.enabled)
        .map(|(id, _)| id.as_str())
        .collect();
    for id in enabling_ids {
        active.insert(id.as_str());
    }

    let mut conflicts_by_mod: BTreeMap<&str, HashSet<String>> = BTreeMap::new();
    for id in enabling_ids {
        if let Some(peers) = adj.get(id.as_str()) {
            for &peer in peers {
                if peer != id.as_str() && active.contains(peer) {
                    conflicts_by_mod
                        .entry(id.as_str())
                        .or_default()
                        .insert(peer.to_string());
                }
            }
        }
    }
    if !conflicts_by_mod.is_empty() {
        let (blamed_id, conflict_ids) = if conflicts_by_mod.contains_key(target_mod_id) {
            let all: HashSet<String> = conflicts_by_mod.into_values().flatten().collect();
            (target_mod_id.to_string(), all)
        } else {
            let (first_id, peers) = conflicts_by_mod.into_iter().next().unwrap();
            (first_id.to_string(), peers)
        };
        let mut sorted: Vec<String> = conflict_ids.into_iter().collect();
        sorted.sort();
        return Err(AppError::ModConflict {
            mod_id: blamed_id,
            conflict_ids: sorted,
        });
    }
    Ok(())
}

fn build_install_plan(cat: &Catalog, game_id: &str, target_mod_id: &str) -> Result<Vec<Mod>> {
    let by_id: HashMap<&str, &Mod> = cat.mods.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut plan: Vec<Mod> = Vec::new();

    fn visit<'a>(
        id: &'a str,
        game_id: &str,
        by_id: &HashMap<&'a str, &'a Mod>,
        color: &mut HashMap<&'a str, u8>,
        plan: &mut Vec<Mod>,
    ) -> Result<()> {
        match color.get(id).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(AppError::Validation {
                    message: format!("cyclic dependency detected involving {id:?}"),
                    details: None,
                });
            }
            _ => {}
        }
        let m = by_id.get(id).copied().ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {id:?} not found in catalog"),
        })?;
        if m.game_id != game_id {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} belongs to game {:?}, not {:?}",
                    m.id, m.game_id, game_id
                ),
                details: None,
            });
        }
        if m.unsupported_strategy {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} uses unsupported install strategy {:?}",
                    m.id, m.install.install_type
                ),
                details: None,
            });
        }
        if m.requires_app_update {
            let min = m.min_app_version.as_deref().unwrap_or("a newer version");
            return Err(AppError::Validation {
                message: format!("mod {:?} requires Rainstaller >= {min}", m.id),
                details: None,
            });
        }
        color.insert(id, 1);
        for dep in &m.requires {
            visit(dep, game_id, by_id, color, plan)?;
        }
        color.insert(id, 2);
        plan.push(m.clone());
        Ok(())
    }

    visit(target_mod_id, game_id, &by_id, &mut color, &mut plan)?;
    Ok(plan)
}

fn find_dependents(gs: &GameState, target_mod_id: &str, enabled_only: bool) -> Vec<String> {
    let mut rev: HashMap<&str, Vec<&str>> = HashMap::new();
    for (id, m) in &gs.mods {
        if enabled_only && !m.enabled {
            continue;
        }
        for dep in &m.requires {
            rev.entry(dep.as_str()).or_default().push(id.as_str());
        }
    }
    for deps in rev.values_mut() {
        deps.sort_unstable();
    }

    let mut visited: HashSet<&str> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    fn visit<'a>(
        id: &'a str,
        rev: &HashMap<&'a str, Vec<&'a str>>,
        visited: &mut HashSet<&'a str>,
        order: &mut Vec<String>,
    ) {
        if let Some(deps) = rev.get(id) {
            for &dep in deps {
                if visited.insert(dep) {
                    visit(dep, rev, visited, order);
                    order.push(dep.to_string());
                }
            }
        }
    }
    visited.insert(target_mod_id);
    visit(target_mod_id, &rev, &mut visited, &mut order);
    order
}

fn find_transitive_deps_for_enable(
    gs: &GameState,
    target_mod_id: &str,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    struct EnableWalk<'a> {
        target: &'a str,
        gs: &'a GameState,
        visited: HashSet<&'a str>,
        missing_seen: HashSet<&'a str>,
        order: Vec<String>,
        disabled: Vec<String>,
        not_installed: Vec<String>,
    }

    impl<'a> EnableWalk<'a> {
        fn visit(&mut self, id: &'a str) {
            if self.visited.contains(id) {
                return;
            }
            let Some(m) = self.gs.mods.get(id) else {
                if self.missing_seen.insert(id) {
                    self.not_installed.push(id.to_string());
                }
                return;
            };
            self.visited.insert(id);
            for dep in &m.requires {
                self.visit(dep);
            }
            if !m.enabled {
                self.order.push(id.to_string());
                if id != self.target {
                    self.disabled.push(id.to_string());
                }
            }
        }
    }

    let mut walk = EnableWalk {
        target: target_mod_id,
        gs,
        visited: HashSet::new(),
        missing_seen: HashSet::new(),
        order: Vec::new(),
        disabled: Vec::new(),
        not_installed: Vec::new(),
    };
    walk.visit(target_mod_id);
    (walk.order, walk.disabled, walk.not_installed)
}

fn sort_mods_topo(
    all_mods: &HashMap<String, &Mod>,
    candidates: &HashSet<String>,
) -> Result<Vec<String>> {
    let mut ids: Vec<&String> = candidates.iter().collect();
    ids.sort();

    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order: Vec<String> = Vec::with_capacity(candidates.len());

    fn visit<'a>(
        id: &'a str,
        all_mods: &'a HashMap<String, &Mod>,
        candidates: &HashSet<String>,
        color: &mut HashMap<&'a str, u8>,
        order: &mut Vec<String>,
    ) -> Result<()> {
        match color.get(id).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(AppError::Validation {
                    message: format!("cyclic dependency detected involving {id:?}"),
                    details: None,
                });
            }
            _ => {}
        }
        let Some(m) = all_mods.get(id) else {
            return Ok(());
        };
        color.insert(id, 1);
        let mut deps: Vec<&str> = m.requires.iter().map(String::as_str).collect();
        deps.sort_unstable();
        for dep in deps {
            visit(dep, all_mods, candidates, color, order)?;
        }
        color.insert(id, 2);
        if candidates.contains(id) {
            order.push(id.to_string());
        }
        Ok(())
    }

    for id in ids {
        visit(id.as_str(), all_mods, candidates, &mut color, &mut order)?;
    }
    Ok(order)
}

fn sort_installed_mods_topo(gs: &GameState, candidates: &HashSet<String>) -> Vec<String> {
    let mut ids: Vec<&String> = candidates.iter().collect();
    ids.sort();

    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order: Vec<String> = Vec::with_capacity(candidates.len());

    fn visit<'a>(
        id: &'a str,
        gs: &'a GameState,
        candidates: &HashSet<String>,
        color: &mut HashMap<&'a str, u8>,
        order: &mut Vec<String>,
    ) {
        if color.get(id).copied().unwrap_or(0) != 0 {
            return;
        }
        let Some(m) = gs.mods.get(id) else {
            return;
        };
        color.insert(id, 1);
        let mut deps: Vec<&str> = m.requires.iter().map(String::as_str).collect();
        deps.sort_unstable();
        for dep in deps {
            visit(dep, gs, candidates, color, order);
        }
        color.insert(id, 2);
        if candidates.contains(id) {
            order.push(id.to_string());
        }
    }

    for id in ids {
        visit(id.as_str(), gs, candidates, &mut color, &mut order);
    }
    order
}

fn detect_unmanaged_bepinex(game_dir: &Path, gs: &GameState) -> bool {
    for m in gs.mods.values() {
        if m.role.eq_ignore_ascii_case("framework") {
            return false;
        }
        if m.files
            .iter()
            .any(|f| normalize_path_key(&f.rel_path).starts_with("bepinex/"))
        {
            return false;
        }
    }
    let Ok(entries) = fs::read_dir(game_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type()
            && ft.is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("bepinex")
        {
            return true;
        }
    }
    false
}

fn collect_unshared_backup_keys(
    gs: &GameState,
    order: &[String],
    exclude_mod_ids: &HashSet<String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut keys = Vec::new();
    for id in order {
        let Some(m) = gs.mods.get(id) else {
            continue;
        };
        for f in &m.files {
            let key = normalize_path_key(&f.rel_path);
            if gs.backups.contains_key(&key)
                && !other_enabled_owns(gs, exclude_mod_ids, &key)
                && seen.insert(key.clone())
            {
                keys.push(key);
            }
        }
    }
    keys
}

fn other_enabled_owns(gs: &GameState, exclude_mod_ids: &HashSet<String>, key: &str) -> bool {
    gs.mods.iter().any(|(id, m)| {
        !exclude_mod_ids.contains(id)
            && m.enabled
            && m.files
                .iter()
                .any(|f| normalize_path_key(&f.rel_path) == key)
    })
}

fn find_catalog_game<'a>(cat: &'a Catalog, game_id: &str) -> Result<&'a Game> {
    cat.games
        .iter()
        .find(|g| g.id == game_id)
        .ok_or_else(|| AppError::NotFound {
            resource: "game".into(),
            message: format!("game {game_id:?} not found in catalog"),
        })
}

pub(crate) fn find_catalog_mod(cat: &Catalog, game_id: &str, mod_id: &str) -> Result<Mod> {
    let m = cat
        .mods
        .iter()
        .find(|m| m.id == mod_id)
        .ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} not found in catalog"),
        })?;
    if m.game_id != game_id {
        return Err(AppError::Validation {
            message: format!(
                "mod {:?} belongs to game {:?}, not {:?}",
                m.id, m.game_id, game_id
            ),
            details: None,
        });
    }
    Ok(m.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Game, GameDetect, Mod, ModDownload},
        config::{Config, USER_AGENT},
        state::{backup_filename, normalize_path_key},
    };
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write, net::SocketAddr, sync::Arc, time::Duration};
    use tempfile::TempDir;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    const GAME_ID: &str = "ror2";
    const GAME_EXE: &str = "Risk of Rain 2.exe";

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        hex::encode(h.finalize())
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                writer.start_file(*name, opts).expect("start zip entry");
                writer.write_all(data).expect("write zip entry");
            }
            writer.finish().expect("finish zip");
        }
        buf.into_inner()
    }

    struct TestServer {
        addr: SocketAddr,
        handle: tokio::task::JoinHandle<()>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn start_server(routes: Vec<(String, Vec<u8>)>) -> TestServer {
        let map: Arc<HashMap<String, Vec<u8>>> = Arc::new(routes.into_iter().collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let map = map.clone();
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let n = match sock.read(&mut req_buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some(body) = map.get(path) {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    } else {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    }
                });
            }
        });
        TestServer { addr, handle }
    }

    async fn start_slow_server(route: String, total_bytes: usize, delay: Duration) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let route = route.clone();
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let n = match sock.read(&mut req_buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if path != route {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                        return;
                    }
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total_bytes}\r\nConnection: close\r\n\r\n"
                    );
                    if sock.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    let chunk = vec![b'x'; 1024];
                    let mut sent = 0;
                    while sent < total_bytes {
                        let to_send = chunk.len().min(total_bytes - sent);
                        if sock.write_all(&chunk[..to_send]).await.is_err() {
                            return;
                        }
                        sent += to_send;
                        tokio::time::sleep(delay).await;
                    }
                });
            }
        });
        TestServer { addr, handle }
    }

    struct Harness {
        _meta_dir: TempDir,
        _game_dir: TempDir,
        game_path: PathBuf,
        cfg_store: ConfigStore,
        state_store: StateStore,
        engine: DeployEngine,
    }

    async fn setup_harness() -> Harness {
        let meta_dir = TempDir::new().expect("meta dir");
        let game_dir = TempDir::new().expect("game dir");
        let game_path = game_dir.path().to_path_buf();
        fs::write(game_path.join(GAME_EXE), b"exe").expect("write exe");

        let cfg_store = ConfigStore::new(meta_dir.path().to_path_buf());
        let mut cfg = Config::default();
        cfg.game_folders.insert(GAME_ID.into(), game_path.clone());
        cfg_store.save(&cfg).await.expect("save cfg");

        let state_store = StateStore::new(cfg_store.state_path());
        let downloader =
            Downloader::with_http_allowed_for_tests(USER_AGENT).expect("test downloader");
        let steam_det = SteamDetector::with_root(meta_dir.path().join("no-steam"));
        let (tx, _rx) = broadcast::channel(64);
        let engine = DeployEngine::new(
            cfg_store.clone(),
            state_store.clone(),
            downloader,
            steam_det,
            tx,
        );
        Harness {
            _meta_dir: meta_dir,
            _game_dir: game_dir,
            game_path,
            cfg_store,
            state_store,
            engine,
        }
    }

    fn base_game() -> Game {
        Game {
            id: GAME_ID.into(),
            name: "Risk of Rain 2".into(),
            detect: GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: GAME_EXE.into(),
            },
        }
    }

    fn make_archive_mod(
        id: &str,
        version: &str,
        role: Option<&str>,
        requires: Vec<&str>,
        url: String,
        bytes: &[u8],
        preserve_paths: Vec<&str>,
    ) -> Mod {
        Mod {
            id: id.into(),
            game_id: GAME_ID.into(),
            name: format!("Mod {id}"),
            summary: String::new(),
            description: None,
            author: None,
            version: version.into(),
            role: role.map(str::to_string),
            tags: vec![],
            min_app_version: None,
            requires: requires.into_iter().map(str::to_string).collect(),
            conflicts: vec![],
            recommends: vec![],
            download: ModDownload {
                urls: vec![url],
                filename: format!("{id}-{version}.zip"),
                size_bytes: bytes.len() as u64,
                sha256: sha256_hex(bytes),
            },
            install: ModInstall {
                install_type: "archive".into(),
                target_dir: String::new(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: vec![],
                preserve_paths: preserve_paths.into_iter().map(str::to_string).collect(),
            },
            unsupported_strategy: false,
            requires_app_update: false,
        }
    }

    fn assert_tmp_clean(game_dir: &Path) {
        let tmp_dir = rainstaller_dir(game_dir).join("tmp");
        if tmp_dir.exists() {
            let entries: Vec<_> = fs::read_dir(&tmp_dir)
                .expect("read tmp dir")
                .map(|e| e.expect("entry").file_name())
                .collect();
            assert!(entries.is_empty(), "leftover tmp entries: {entries:?}");
        }
    }

    #[tokio::test]
    async fn install_mod_with_dependency_and_unmanaged_bepinex_notice() {
        let h = setup_harness().await;
        fs::create_dir_all(h.game_path.join("BepInEx").join("plugins")).expect("mkdir");

        let fw_zip = make_zip(&[
            ("winhttp.dll", b"doorstop"),
            ("BepInEx/core/core.dll", b"core"),
        ]);
        let plugin_zip = make_zip(&[
            ("BepInEx/plugins/my.dll", b"plugin-v1"),
            ("BepInEx/config/my.cfg", b"default-cfg"),
        ]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/plugin.zip".into(), plugin_zip.clone()),
        ])
        .await;

        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "bepinex",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "plugin",
                    "1.0.0",
                    Some("plugin"),
                    vec!["bepinex"],
                    format!("http://{}/plugin.zip", srv.addr),
                    &plugin_zip,
                    vec![],
                ),
            ],
        };

        let res = h
            .engine
            .install_mod(&cat, GAME_ID, "plugin", CancellationToken::new())
            .await
            .expect("install plugin");
        assert_eq!(res.installed, vec!["bepinex", "plugin"]);
        assert_eq!(res.notices.len(), 1);
        assert!(res.notices[0].contains("BepInEx"));

        assert_eq!(
            fs::read(h.game_path.join("winhttp.dll")).unwrap(),
            b"doorstop"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/my.dll")).unwrap(),
            b"plugin-v1"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/my.cfg")).unwrap(),
            b"default-cfg"
        );

        let st = h.state_store.load().await.expect("load state");
        assert_eq!(st.schema_version, 2);
        let gs = &st.games[GAME_ID];
        assert_eq!(gs.deployed_root.as_deref(), Some(h.game_path.as_path()));
        assert!(gs.mods["bepinex"].enabled);
        assert!(gs.mods["plugin"].enabled);
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn install_mod_rejects_collision_and_cleans_stage() {
        let h = setup_harness().await;
        let zip_a = make_zip(&[("BepInEx/plugins/shared.dll", b"aaa")]);
        let zip_b = make_zip(&[("bepinex/plugins/SHARED.dll", b"bbb")]);
        let srv = start_server(vec![
            ("/a.zip".into(), zip_a.clone()),
            ("/b.zip".into(), zip_b.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "a",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/a.zip", srv.addr),
                    &zip_a,
                    vec![],
                ),
                make_archive_mod(
                    "b",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/b.zip", srv.addr),
                    &zip_b,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect_err("collision must fail");
        assert!(matches!(err, AppError::Conflict { .. }), "got {err:?}");
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/shared.dll")).unwrap(),
            b"aaa"
        );
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn install_backs_up_unowned_file_and_disable_restores_and_deletes_bak() {
        let h = setup_harness().await;
        let target = h.game_path.join("winhttp.dll");
        fs::write(&target, b"original-winhttp").expect("write original");

        let fw_zip = make_zip(&[("winhttp.dll", b"modded-winhttp")]);
        let srv = start_server(vec![("/fw.zip".into(), fw_zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "fw", CancellationToken::new())
            .await
            .expect("install fw");
        assert_eq!(fs::read(&target).unwrap(), b"modded-winhttp");
        let bak_path = backups_dir(&h.game_path).join(backup_filename("winhttp.dll"));
        assert_eq!(fs::read(&bak_path).unwrap(), b"original-winhttp");

        h.engine
            .disable_mod(GAME_ID, "fw", false, CancellationToken::new())
            .await
            .expect("disable fw");
        assert_eq!(fs::read(&target).unwrap(), b"original-winhttp");
        assert!(
            !bak_path.exists(),
            "backup blob must be deleted after commit"
        );
        assert_eq!(
            fs::read(disabled_mod_dir(&h.game_path, "fw").join("winhttp.dll")).unwrap(),
            b"modded-winhttp"
        );
        let st = h.state_store.load().await.expect("state");
        assert!(
            !st.games[GAME_ID]
                .backups
                .contains_key(&normalize_path_key("winhttp.dll"))
        );
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn disable_and_enable_zero_copy_preserve_config_and_enforce_deps() {
        let h = setup_harness().await;
        let fw_zip = make_zip(&[("BepInEx/core/fw.dll", b"fw")]);
        let plugin_zip = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p"),
            ("BepInEx/config/p.cfg", b"default"),
        ]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/p.zip".into(), plugin_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "fw",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "p",
                    "1.0.0",
                    Some("plugin"),
                    vec!["fw"],
                    format!("http://{}/p.zip", srv.addr),
                    &plugin_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
            .await
            .expect("install p");

        fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"user-edited").expect("edit cfg");

        let err = h
            .engine
            .disable_mod(GAME_ID, "fw", false, CancellationToken::new())
            .await
            .expect_err("must reject disabling required dep");
        assert!(matches!(err, AppError::Dependents { .. }), "got {err:?}");

        let disabled = h
            .engine
            .disable_mod(GAME_ID, "fw", true, CancellationToken::new())
            .await
            .expect("cascade disable");
        assert_eq!(disabled, vec!["p", "fw"]);
        assert!(!h.game_path.join("BepInEx/plugins/p.dll").exists());
        assert!(!h.game_path.join("BepInEx/core/fw.dll").exists());
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"user-edited"
        );
        assert_eq!(
            fs::read(disabled_mod_dir(&h.game_path, "p").join("BepInEx/plugins/p.dll")).unwrap(),
            b"p"
        );

        let err = h
            .engine
            .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
            .await
            .expect_err("must reject disabled dep");
        assert!(matches!(err, AppError::MissingDeps { .. }), "got {err:?}");

        let enabled = h
            .engine
            .enable_mod(None, GAME_ID, "p", true, CancellationToken::new())
            .await
            .expect("enable with deps");
        assert_eq!(enabled, vec!["fw", "p"]);
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/p.dll")).unwrap(),
            b"p"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"user-edited"
        );
        assert!(!disabled_mod_dir(&h.game_path, "p").exists());
        assert!(!disabled_mod_dir(&h.game_path, "fw").exists());
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_mod_enabled_disabled_and_update_all_topo_order() {
        let h = setup_harness().await;
        fs::write(h.game_path.join("old-only.txt"), b"orig-old").expect("orig old");

        let dep_v1 = make_zip(&[("BepInEx/core/dep.dll", b"dep-v1")]);
        let dep_v2 = make_zip(&[("BepInEx/core/dep.dll", b"dep-v2")]);
        let app_v1 = make_zip(&[
            ("BepInEx/plugins/app.dll", b"app-v1"),
            ("BepInEx/config/app.cfg", b"cfg-v1"),
            ("old-only.txt", b"mod-old-v1"),
        ]);
        let app_v2 = make_zip(&[
            ("BepInEx/plugins/app.dll", b"app-v2"),
            ("BepInEx/config/app.cfg", b"cfg-v2"),
        ]);
        let off_v1 = make_zip(&[("BepInEx/plugins/off.dll", b"off-v1")]);
        let off_v2 = make_zip(&[("BepInEx/plugins/off.dll", b"off-v2")]);

        let srv = start_server(vec![
            ("/dep1.zip".into(), dep_v1.clone()),
            ("/dep2.zip".into(), dep_v2.clone()),
            ("/app1.zip".into(), app_v1.clone()),
            ("/app2.zip".into(), app_v2.clone()),
            ("/off1.zip".into(), off_v1.clone()),
            ("/off2.zip".into(), off_v2.clone()),
        ])
        .await;

        let cat_v1 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "dep",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/dep1.zip", srv.addr),
                    &dep_v1,
                    vec![],
                ),
                make_archive_mod(
                    "app",
                    "1.0.0",
                    Some("plugin"),
                    vec!["dep"],
                    format!("http://{}/app1.zip", srv.addr),
                    &app_v1,
                    vec![],
                ),
                make_archive_mod(
                    "off",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/off1.zip", srv.addr),
                    &off_v1,
                    vec![],
                ),
            ],
        };
        h.engine
            .install_mod(&cat_v1, GAME_ID, "app", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "off", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "off", false, CancellationToken::new())
            .await
            .unwrap();

        fs::write(h.game_path.join("BepInEx/config/app.cfg"), b"cfg-user").unwrap();

        let cat_v2 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "dep",
                    "beta-2",
                    Some("framework"),
                    vec![],
                    format!("http://{}/dep2.zip", srv.addr),
                    &dep_v2,
                    vec![],
                ),
                make_archive_mod(
                    "app",
                    "2.0.0",
                    Some("plugin"),
                    vec!["dep"],
                    format!("http://{}/app2.zip", srv.addr),
                    &app_v2,
                    vec![],
                ),
                make_archive_mod(
                    "off",
                    "2.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/off2.zip", srv.addr),
                    &off_v2,
                    vec![],
                ),
            ],
        };

        let mut cat_bad = cat_v2.clone();
        cat_bad.mods[1].download.urls = vec![format!("http://{}/missing.zip", srv.addr)];
        assert!(
            h.engine
                .update_mod(&cat_bad, GAME_ID, "app", CancellationToken::new())
                .await
                .is_err()
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/app.dll")).unwrap(),
            b"app-v1"
        );
        assert_eq!(
            fs::read(h.game_path.join("old-only.txt")).unwrap(),
            b"mod-old-v1"
        );

        let res = h
            .engine
            .update_all(&cat_v2, GAME_ID, CancellationToken::new())
            .await
            .expect("update_all");
        assert_eq!(res.updated, vec!["dep", "app", "off"]);
        assert!(res.failed.is_empty());

        assert_eq!(
            fs::read(h.game_path.join("BepInEx/core/dep.dll")).unwrap(),
            b"dep-v2"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/app.dll")).unwrap(),
            b"app-v2"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/app.cfg")).unwrap(),
            b"cfg-user"
        );
        assert_eq!(
            fs::read(h.game_path.join("old-only.txt")).unwrap(),
            b"orig-old"
        );
        assert!(
            !backups_dir(&h.game_path)
                .join(backup_filename("old-only.txt"))
                .exists()
        );
        assert_eq!(
            fs::read(disabled_mod_dir(&h.game_path, "off").join("BepInEx/plugins/off.dll"))
                .unwrap(),
            b"off-v2"
        );
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn uninstall_mod_enabled_disabled_cascade_and_remove_modified_configs() {
        let h = setup_harness().await;
        let fw_zip = make_zip(&[("BepInEx/core/fw.dll", b"fw")]);
        let p_zip = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p"),
            ("BepInEx/config/p.cfg", b"default"),
        ]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/p.zip".into(), p_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "fw",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "p",
                    "1.0.0",
                    Some("plugin"),
                    vec!["fw"],
                    format!("http://{}/p.zip", srv.addr),
                    &p_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited").unwrap();

        let err = h
            .engine
            .uninstall_mod(GAME_ID, "fw", false, false, CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Dependents { .. }), "got {err:?}");

        h.engine
            .disable_mod(GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        let removed = h
            .engine
            .uninstall_mod(GAME_ID, "p", false, false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(removed, vec!["p"]);
        assert!(!disabled_mod_dir(&h.game_path, "p").exists());
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"edited"
        );

        // Reinstall p (backing up the pre-existing "edited" cfg), edit again,
        // then cascade uninstall fw with remove_modified_configs = true -> restores backed-up "edited".
        h.engine
            .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited-again").unwrap();
        let removed2 = h
            .engine
            .uninstall_mod(GAME_ID, "fw", true, true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(removed2, vec!["p", "fw"]);
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"edited"
        );
        assert!(
            !rainstaller_dir(&h.game_path).exists(),
            "empty .rainstaller dir should be pruned"
        );

        // Fresh install without pre-existing cfg + edit + remove_modified_configs = true -> deletes cfg completely.
        fs::remove_file(h.game_path.join("BepInEx/config/p.cfg")).unwrap();
        h.engine
            .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited-fresh").unwrap();
        let removed3 = h
            .engine
            .uninstall_mod(GAME_ID, "fw", true, true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(removed3, vec!["p", "fw"]);
        assert!(!h.game_path.join("BepInEx/config/p.cfg").exists());
        assert!(
            !rainstaller_dir(&h.game_path).exists(),
            "empty .rainstaller dir should be pruned"
        );
    }

    #[tokio::test]
    async fn cancel_operation_cleans_stage_dir() {
        let h = setup_harness().await;
        let srv =
            start_slow_server("/slow.zip".into(), 512 * 1024, Duration::from_millis(20)).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![Mod {
                id: "slow".into(),
                game_id: GAME_ID.into(),
                name: "Slow".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: "1.0.0".into(),
                role: Some("plugin".into()),
                tags: vec![],
                min_app_version: None,
                requires: vec![],
                conflicts: vec![],
                recommends: vec![],
                download: ModDownload {
                    urls: vec![format!("http://{}/slow.zip", srv.addr)],
                    filename: "slow.zip".into(),
                    size_bytes: 512 * 1024,
                    sha256: "0".repeat(64),
                },
                install: ModInstall {
                    install_type: "archive".into(),
                    target_dir: String::new(),
                    target_name: None,
                    archive_root: None,
                    strip_components: 0,
                    exclude: vec![],
                    preserve_paths: vec![],
                },
                unsupported_strategy: false,
                requires_app_update: false,
            }],
        };

        let engine = h.engine.clone();
        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            engine.cancel_operation("slow")
        });
        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "slow", CancellationToken::new())
            .await
            .expect_err("cancelled install must fail");
        let _ = cancel_task.await;
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert_tmp_clean(&h.game_path);
        let st = h.state_store.load().await.unwrap();
        assert!(st.games.get(GAME_ID).is_none_or(|g| g.mods.is_empty()));
    }

    #[tokio::test]
    async fn set_and_reset_game_folder_respect_enabled_mods() {
        let h = setup_harness().await;
        let other_dir = TempDir::new().expect("other dir");
        fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

        let zip = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &zip,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();

        let err = h
            .engine
            .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::EnabledModsExist { .. }),
            "got {err:?}"
        );

        let err = h.engine.reset_game_folder(GAME_ID).await.unwrap_err();
        assert!(
            matches!(err, AppError::EnabledModsExist { .. }),
            "got {err:?}"
        );

        h.engine
            .disable_mod(GAME_ID, "a", false, CancellationToken::new())
            .await
            .unwrap();

        h.engine
            .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
            .await
            .unwrap();
        let cfg = h.cfg_store.load().await.unwrap();
        assert_eq!(
            cfg.game_folders.get(GAME_ID),
            Some(&other_dir.path().to_path_buf())
        );

        h.engine.reset_game_folder(GAME_ID).await.unwrap();
        let cfg = h.cfg_store.load().await.unwrap();
        assert!(!cfg.game_folders.contains_key(GAME_ID));
    }

    #[cfg(windows)]
    mod windows_lock_tests {
        use super::*;
        use std::os::windows::fs::OpenOptionsExt;

        fn lock_exclusive(path: &Path) -> fs::File {
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(path)
                .expect("open exclusive lock")
        }

        #[tokio::test]
        async fn install_mod_rolls_back_on_locked_second_file() {
            let h = setup_harness().await;
            let f1 = h.game_path.join("a.dll");
            let f2 = h.game_path.join("b.dll");
            fs::write(&f1, b"orig-a").unwrap();
            fs::write(&f2, b"orig-b").unwrap();

            let zip = make_zip(&[("a.dll", b"new-a"), ("b.dll", b"new-b")]);
            let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
            let cat = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/m.zip", srv.addr),
                    &zip,
                    vec![],
                )],
            };

            let _guard = lock_exclusive(&f2);
            let err = h
                .engine
                .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
                .await
                .expect_err("locked file must fail");
            assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
            drop(_guard);

            assert_eq!(fs::read(&f1).unwrap(), b"orig-a");
            assert_eq!(fs::read(&f2).unwrap(), b"orig-b");
            assert!(
                !backups_dir(&h.game_path)
                    .join(backup_filename("a.dll"))
                    .exists()
            );
            let st = h.state_store.load().await.unwrap();
            assert!(st.games.get(GAME_ID).is_none_or(|g| g.mods.is_empty()));
            assert_tmp_clean(&h.game_path);
        }

        #[tokio::test]
        async fn disable_mod_rolls_back_on_locked_second_file() {
            let h = setup_harness().await;
            let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
            let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
            let cat = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/m.zip", srv.addr),
                    &zip,
                    vec![],
                )],
            };
            h.engine
                .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
                .await
                .unwrap();

            let _guard = lock_exclusive(&h.game_path.join("b.dll"));
            let err = h
                .engine
                .disable_mod(GAME_ID, "m", false, CancellationToken::new())
                .await
                .expect_err("locked file must fail");
            assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
            drop(_guard);

            assert_eq!(fs::read(h.game_path.join("a.dll")).unwrap(), b"mod-a");
            assert_eq!(fs::read(h.game_path.join("b.dll")).unwrap(), b"mod-b");
            assert!(!disabled_mod_dir(&h.game_path, "m").join("a.dll").exists());
            let st = h.state_store.load().await.unwrap();
            assert!(st.games[GAME_ID].mods["m"].enabled);
            assert_tmp_clean(&h.game_path);
        }

        #[tokio::test]
        async fn enable_mod_rolls_back_on_locked_second_file() {
            let h = setup_harness().await;
            let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
            let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
            let cat = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/m.zip", srv.addr),
                    &zip,
                    vec![],
                )],
            };
            h.engine
                .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
                .await
                .unwrap();
            h.engine
                .disable_mod(GAME_ID, "m", false, CancellationToken::new())
                .await
                .unwrap();

            let f2 = h.game_path.join("b.dll");
            fs::write(&f2, b"blocker").unwrap();
            let _guard = lock_exclusive(&f2);

            let err = h
                .engine
                .enable_mod(None, GAME_ID, "m", false, CancellationToken::new())
                .await
                .expect_err("locked file must fail");
            assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
            drop(_guard);

            assert!(!h.game_path.join("a.dll").exists());
            assert_eq!(fs::read(&f2).unwrap(), b"blocker");
            assert_eq!(
                fs::read(disabled_mod_dir(&h.game_path, "m").join("a.dll")).unwrap(),
                b"mod-a"
            );
            assert_eq!(
                fs::read(disabled_mod_dir(&h.game_path, "m").join("b.dll")).unwrap(),
                b"mod-b"
            );
            let st = h.state_store.load().await.unwrap();
            assert!(!st.games[GAME_ID].mods["m"].enabled);
            assert_tmp_clean(&h.game_path);
        }

        #[tokio::test]
        async fn update_mod_rolls_back_on_locked_second_file() {
            let h = setup_harness().await;
            let v1 = make_zip(&[
                ("a.dll", b"a-v1"),
                ("b.dll", b"b-v1"),
                ("old.txt", b"old-v1"),
            ]);
            let v2 = make_zip(&[("a.dll", b"a-v2"), ("b.dll", b"b-v2")]);
            let srv = start_server(vec![
                ("/v1.zip".into(), v1.clone()),
                ("/v2.zip".into(), v2.clone()),
            ])
            .await;
            let cat_v1 = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/v1.zip", srv.addr),
                    &v1,
                    vec![],
                )],
            };
            let cat_v2 = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "2.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/v2.zip", srv.addr),
                    &v2,
                    vec![],
                )],
            };
            h.engine
                .install_mod(&cat_v1, GAME_ID, "m", CancellationToken::new())
                .await
                .unwrap();

            let _guard = lock_exclusive(&h.game_path.join("b.dll"));
            let err = h
                .engine
                .update_mod(&cat_v2, GAME_ID, "m", CancellationToken::new())
                .await
                .expect_err("locked file must fail");
            assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
            drop(_guard);

            assert_eq!(fs::read(h.game_path.join("a.dll")).unwrap(), b"a-v1");
            assert_eq!(fs::read(h.game_path.join("b.dll")).unwrap(), b"b-v1");
            assert_eq!(fs::read(h.game_path.join("old.txt")).unwrap(), b"old-v1");
            let st = h.state_store.load().await.unwrap();
            assert_eq!(st.games[GAME_ID].mods["m"].version, "1.0.0");
            assert_tmp_clean(&h.game_path);
        }

        #[tokio::test]
        async fn remove_files_rolls_back_restored_bak_over_deleted_file_on_locked_second_file() {
            let h = setup_harness().await;
            let f1 = h.game_path.join("a.dll");
            let f2 = h.game_path.join("b.dll");
            fs::write(&f1, b"orig-a").unwrap();
            fs::write(&f2, b"orig-b").unwrap();

            let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
            let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
            let cat = Catalog {
                schema_version: 2,
                catalog_id: "test".into(),
                catalog_name: "Test".into(),
                updated_at: String::new(),
                min_app_version: None,
                games: vec![base_game()],
                mods: vec![make_archive_mod(
                    "m",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/m.zip", srv.addr),
                    &zip,
                    vec![],
                )],
            };
            h.engine
                .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
                .await
                .unwrap();

            // Simulate user deleting a.dll externally while b.dll is locked.
            fs::remove_file(&f1).unwrap();
            let _guard = lock_exclusive(&f2);
            let err = h
                .engine
                .uninstall_mod(GAME_ID, "m", false, false, CancellationToken::new())
                .await
                .expect_err("locked file must fail");
            assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
            drop(_guard);

            // Restored backup over the externally deleted file must have been rolled back.
            assert!(
                !f1.exists(),
                "restored .bak over deleted file must be undone"
            );
            assert_eq!(fs::read(&f2).unwrap(), b"mod-b");
            assert_eq!(
                fs::read(backups_dir(&h.game_path).join(backup_filename("a.dll"))).unwrap(),
                b"orig-a"
            );
            let st = h.state_store.load().await.unwrap();
            assert!(st.games[GAME_ID].mods.contains_key("m"));
            assert_tmp_clean(&h.game_path);
        }
    }

    #[tokio::test]
    async fn enabled_mods_never_persist_preserved_on_disable() {
        let h = setup_harness().await;
        let v1 = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p-v1"),
            ("BepInEx/config/p.cfg", b"cfg-v1"),
        ]);
        let v2 = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p-v2"),
            ("BepInEx/config/p.cfg", b"cfg-v2"),
        ]);
        let srv = start_server(vec![
            ("/v1.zip".into(), v1.clone()),
            ("/v2.zip".into(), v2.clone()),
        ])
        .await;
        let cat_v1 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "p",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/v1.zip", srv.addr),
                &v1,
                vec![],
            )],
        };
        let cat_v2 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "p",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/v2.zip", srv.addr),
                &v2,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat_v1, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"user-cfg").unwrap();

        h.engine
            .disable_mod(GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        let st_off = h.state_store.load().await.unwrap();
        let cfg_off = st_off.games[GAME_ID].mods["p"]
            .files
            .iter()
            .find(|f| f.rel_path.ends_with("p.cfg"))
            .unwrap();
        assert!(cfg_off.preserved_on_disable);

        h.engine
            .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        let st_on = h.state_store.load().await.unwrap();
        assert!(
            st_on.games[GAME_ID].mods["p"]
                .files
                .iter()
                .all(|f| !f.preserved_on_disable)
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"user-cfg"
        );

        h.engine
            .update_mod(&cat_v2, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        let st_upd = h.state_store.load().await.unwrap();
        assert!(
            st_upd.games[GAME_ID].mods["p"]
                .files
                .iter()
                .all(|f| !f.preserved_on_disable)
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
            b"user-cfg"
        );
    }

    #[tokio::test]
    async fn set_game_folder_rejects_switch_when_enabled_mods_with_unset_deployed_root() {
        let h = setup_harness().await;
        let other_dir = TempDir::new().expect("other dir");
        fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

        h.state_store
            .update(|s| {
                let gs = s.ensure_game(GAME_ID);
                gs.deployed_root = None;
                gs.mods.insert(
                    "m".into(),
                    InstalledMod {
                        id: "m".into(),
                        game_id: GAME_ID.into(),
                        name: "M".into(),
                        version: "1.0.0".into(),
                        role: "plugin".into(),
                        enabled: true,
                        status: ModStatus::Ok,
                        requires: vec![],
                        conflicts: vec![],
                        installed_at: String::new(),
                        updated_at: String::new(),
                        files: vec![],
                    },
                );
                Ok(())
            })
            .await
            .unwrap();

        let err = h
            .engine
            .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
            .await
            .expect_err("must reject switching when enabled mod exists with None deployed_root");
        assert!(
            matches!(err, AppError::EnabledModsExist { .. }),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn install_and_update_all_reject_unsafe_mod_ids() {
        let h = setup_harness().await;
        let bad_zip = make_zip(&[("BepInEx/plugins/bad.dll", b"bad")]);
        let srv = start_server(vec![("/bad.zip".into(), bad_zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "../evil",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/bad.zip", srv.addr),
                    &bad_zip,
                    vec![],
                ),
                make_archive_mod(
                    "good",
                    "1.0.0",
                    Some("plugin"),
                    vec!["../evil"],
                    format!("http://{}/bad.zip", srv.addr),
                    &bad_zip,
                    vec![],
                ),
            ],
        };

        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "good", CancellationToken::new())
            .await
            .expect_err("unsafe dep mod_id must fail");
        assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");

        let gd = h.game_path.clone();
        h.state_store
            .update(move |s| {
                let gs = s.ensure_game(GAME_ID);
                gs.deployed_root = Some(gd);
                gs.mods.insert(
                    "../evil".into(),
                    InstalledMod {
                        id: "../evil".into(),
                        game_id: GAME_ID.into(),
                        name: "Evil".into(),
                        version: "0.1.0".into(),
                        role: "plugin".into(),
                        enabled: true,
                        status: ModStatus::Ok,
                        requires: vec![],
                        conflicts: vec![],
                        installed_at: String::new(),
                        updated_at: String::new(),
                        files: vec![],
                    },
                );
                Ok(())
            })
            .await
            .unwrap();

        let err = h
            .engine
            .update_all(&cat, GAME_ID, CancellationToken::new())
            .await
            .expect_err("update_all must reject unsafe mod_id");
        assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn install_enable_and_update_enforce_conflicts_and_min_app_version() {
        let h = setup_harness().await;
        let z_a = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
        let z_b = make_zip(&[("BepInEx/plugins/b.dll", b"b")]);
        let srv = start_server(vec![
            ("/a.zip".into(), z_a.clone()),
            ("/b.zip".into(), z_b.clone()),
        ])
        .await;

        let mut mod_a = make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &z_a,
            vec![],
        );
        mod_a.conflicts = vec!["b".into()];
        let mut mod_b = make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/b.zip", srv.addr),
            &z_b,
            vec![],
        );
        let mut cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![mod_a.clone(), mod_b.clone()],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect_err("install b conflicts with a");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

        h.engine
            .disable_mod(GAME_ID, "a", false, CancellationToken::new())
            .await
            .expect("disable a");
        h.engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect("install b while a disabled");

        let err = h
            .engine
            .enable_mod(Some(&cat), GAME_ID, "a", false, CancellationToken::new())
            .await
            .expect_err("enable a conflicts with enabled b");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

        // requires_app_update blocks update_mod
        mod_b.version = "2.0.0".into();
        mod_b.requires_app_update = true;
        mod_b.min_app_version = Some("99.0.0".into());
        cat.mods[1] = mod_b;
        let err = h
            .engine
            .update_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect_err("requires_app_update must block update");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn set_and_reset_game_folder_recover_when_old_folder_deleted() {
        let h = setup_harness().await;
        let new_dir = TempDir::new().expect("new dir");
        fs::write(new_dir.path().join(GAME_EXE), b"exe").expect("write exe");
        fs::write(h.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");

        let z_a = make_zip(&[("winhttp.dll", b"modded"), ("BepInEx/plugins/a.dll", b"a")]);
        let z_b = make_zip(&[("BepInEx/plugins/b.dll", b"b")]);
        let z_c = make_zip(&[("BepInEx/plugins/c.dll", b"c")]);
        let srv = start_server(vec![
            ("/a.zip".into(), z_a.clone()),
            ("/b.zip".into(), z_b.clone()),
            ("/c.zip".into(), z_c.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "a",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/a.zip", srv.addr),
                    &z_a,
                    vec![],
                ),
                make_archive_mod(
                    "b",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/b.zip", srv.addr),
                    &z_b,
                    vec![],
                ),
                make_archive_mod(
                    "c",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/c.zip", srv.addr),
                    &z_c,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "b", false, CancellationToken::new())
            .await
            .unwrap();
        assert!(
            !h.state_store.load().await.unwrap().games[GAME_ID]
                .backups
                .is_empty()
        );

        fs::remove_dir_all(&h.game_path).expect("delete old game dir");

        // Reconcile must not wipe state when the folder is missing (e.g. unplugged drive).
        let rec = h.engine.reconcile_game(GAME_ID).await.unwrap();
        assert_eq!(rec.mods.len(), 2);
        assert!(rec.mods["a"].enabled);
        assert!(!rec.backups.is_empty());

        // install_mod and enable_mod must still fail when the folder is missing.
        let install_err = h
            .engine
            .install_mod(&cat, GAME_ID, "c", CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(install_err, AppError::GameExeMissing { .. }));
        let enable_err = h
            .engine
            .enable_mod(Some(&cat), GAME_ID, "b", false, CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(enable_err, AppError::GameExeMissing { .. }));

        let cleared = h
            .engine
            .set_game_folder(GAME_ID, new_dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(cleared, vec!["a", "b"]);
        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert!(gs.mods.is_empty());
        assert!(gs.backups.is_empty());
        assert_eq!(gs.deployed_root.as_deref(), Some(new_dir.path()));
        let cfg = h.cfg_store.load().await.unwrap();
        assert_eq!(
            cfg.game_folders.get(GAME_ID),
            Some(&new_dir.path().to_path_buf())
        );

        // Reset after deleting folder also clears orphaned mods/backups and deployed_root.
        let h2 = setup_harness().await;
        fs::write(h2.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
        h2.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        fs::remove_dir_all(&h2.game_path).expect("delete old game dir 2");

        let cleared = h2.engine.reset_game_folder(GAME_ID).await.unwrap();
        assert_eq!(cleared, vec!["a"]);
        let st2 = h2.state_store.load().await.unwrap();
        let gs2 = &st2.games[GAME_ID];
        assert!(gs2.mods.is_empty());
        assert!(gs2.backups.is_empty());
        assert!(gs2.deployed_root.is_none());
        let cfg2 = h2.cfg_store.load().await.unwrap();
        assert!(!cfg2.game_folders.contains_key(GAME_ID));
    }

    #[tokio::test]
    async fn set_game_folder_blocks_when_old_folder_exists_even_without_exe() {
        let h = setup_harness().await;
        let other_dir = TempDir::new().expect("other dir");
        fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

        let zip = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &zip,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        fs::remove_file(h.game_path.join(GAME_EXE)).expect("delete only exe");

        let err = h
            .engine
            .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::EnabledModsExist { .. }),
            "got {err:?}"
        );
        let err = h.engine.reset_game_folder(GAME_ID).await.unwrap_err();
        assert!(
            matches!(err, AppError::EnabledModsExist { .. }),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn disable_and_uninstall_succeed_when_game_folder_deleted() {
        let z_base = make_zip(&[
            ("winhttp.dll", b"modded-base"),
            ("BepInEx/core/base.dll", b"base"),
        ]);
        let z_child = make_zip(&[("BepInEx/plugins/child.dll", b"child")]);
        let z_off = make_zip(&[("BepInEx/plugins/off.dll", b"off")]);
        let srv = start_server(vec![
            ("/base.zip".into(), z_base.clone()),
            ("/child.zip".into(), z_child.clone()),
            ("/off.zip".into(), z_off.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "base",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/base.zip", srv.addr),
                    &z_base,
                    vec![],
                ),
                make_archive_mod(
                    "child",
                    "1.0.0",
                    Some("plugin"),
                    vec!["base"],
                    format!("http://{}/child.zip", srv.addr),
                    &z_child,
                    vec![],
                ),
                make_archive_mod(
                    "off",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/off.zip", srv.addr),
                    &z_off,
                    vec![],
                ),
            ],
        };

        // disable_mod with deleted game folder clears target + cascaded dependents + unshared backups.
        let h1 = setup_harness().await;
        fs::write(h1.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
        h1.engine
            .install_mod(&cat, GAME_ID, "child", CancellationToken::new())
            .await
            .unwrap();
        fs::remove_dir_all(&h1.game_path).expect("delete game dir");

        let disabled = h1
            .engine
            .disable_mod(GAME_ID, "base", true, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(disabled, vec!["child", "base"]);
        assert!(!h1.game_path.exists());
        let st1 = h1.state_store.load().await.unwrap();
        assert!(st1.games[GAME_ID].mods.is_empty());
        assert!(st1.games[GAME_ID].backups.is_empty());

        // uninstall_mod with deleted game folder clears enabled & disabled mods + unshared backups.
        let h2 = setup_harness().await;
        fs::write(h2.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
        h2.engine
            .install_mod(&cat, GAME_ID, "base", CancellationToken::new())
            .await
            .unwrap();
        h2.engine
            .install_mod(&cat, GAME_ID, "off", CancellationToken::new())
            .await
            .unwrap();
        h2.engine
            .disable_mod(GAME_ID, "off", false, CancellationToken::new())
            .await
            .unwrap();
        fs::remove_dir_all(&h2.game_path).expect("delete game dir");

        h2.engine
            .uninstall_mod(GAME_ID, "base", false, false, CancellationToken::new())
            .await
            .unwrap();
        let st2 = h2.state_store.load().await.unwrap();
        assert!(!st2.games[GAME_ID].mods.contains_key("base"));
        assert!(st2.games[GAME_ID].backups.is_empty());
        assert!(st2.games[GAME_ID].mods.contains_key("off"));

        h2.engine
            .uninstall_mod(GAME_ID, "off", false, false, CancellationToken::new())
            .await
            .unwrap();
        assert!(!h2.game_path.exists());
        let st2 = h2.state_store.load().await.unwrap();
        assert!(st2.games[GAME_ID].mods.is_empty());
        assert!(st2.games[GAME_ID].backups.is_empty());
    }

    #[tokio::test]
    async fn disable_mod_missing_deployed_file_restores_backup_or_prunes_stale() {
        let zip = make_zip(&[
            ("winhttp.dll", b"modded-win"),
            ("BepInEx/plugins/a.dll", b"a"),
        ]);
        let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &zip,
                vec![],
            )],
        };

        // Case 1: folder exists (even without exe), deployed file deleted, .bak exists -> restore backup.
        let h1 = setup_harness().await;
        fs::write(h1.game_path.join("winhttp.dll"), b"vanilla-win").expect("write vanilla");
        h1.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        let bak_file = h1.state_store.load().await.unwrap().games[GAME_ID].backups
            [&normalize_path_key("winhttp.dll")]
            .backup_file
            .clone();
        let bak_path = backups_dir(&h1.game_path).join(&bak_file);
        assert!(bak_path.exists());

        fs::remove_file(h1.game_path.join(GAME_EXE)).expect("delete exe");
        fs::remove_file(h1.game_path.join("winhttp.dll")).expect("delete deployed winhttp");

        h1.engine
            .disable_mod(GAME_ID, "a", false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            fs::read(h1.game_path.join("winhttp.dll")).unwrap(),
            b"vanilla-win"
        );
        assert!(!bak_path.exists());
        let st1 = h1.state_store.load().await.unwrap();
        assert!(st1.games[GAME_ID].mods.contains_key("a"));
        assert!(!st1.games[GAME_ID].mods["a"].enabled);
        assert!(st1.games[GAME_ID].backups.is_empty());

        // Case 2: folder exists, deployed file AND .bak both deleted -> prune stale backup record.
        let h2 = setup_harness().await;
        fs::write(h2.game_path.join("winhttp.dll"), b"vanilla-win").expect("write vanilla");
        h2.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        let bak_file2 = h2.state_store.load().await.unwrap().games[GAME_ID].backups
            [&normalize_path_key("winhttp.dll")]
            .backup_file
            .clone();
        let bak_path2 = backups_dir(&h2.game_path).join(&bak_file2);
        fs::remove_file(h2.game_path.join("winhttp.dll")).expect("delete deployed winhttp");
        fs::remove_file(&bak_path2).expect("delete bak");

        h2.engine
            .disable_mod(GAME_ID, "a", false, CancellationToken::new())
            .await
            .unwrap();
        assert!(!h2.game_path.join("winhttp.dll").exists());
        let st2 = h2.state_store.load().await.unwrap();
        assert!(st2.games[GAME_ID].mods.contains_key("a"));
        assert!(!st2.games[GAME_ID].mods["a"].enabled);
        assert!(st2.games[GAME_ID].backups.is_empty());
    }

    #[tokio::test]
    async fn successful_and_failed_install_remove_empty_tmp_dir() {
        let h = setup_harness().await;
        let good_zip = make_zip(&[("plugins/ok.dll", b"ok-bytes")]);
        let bad_zip = b"not-a-valid-zip-archive".to_vec();
        let srv = start_server(vec![
            ("/ok.zip".into(), good_zip.clone()),
            ("/bad.zip".into(), bad_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "tmp-clean".into(),
            catalog_name: "Tmp Clean".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "ok-mod",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/ok.zip", srv.addr),
                    &good_zip,
                    vec![],
                ),
                make_archive_mod(
                    "bad-mod",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/bad.zip", srv.addr),
                    &bad_zip,
                    vec![],
                ),
            ],
        };

        let tmp_dir = rainstaller_dir(&h.game_path).join("tmp");

        h.engine
            .install_mod(&cat, GAME_ID, "ok-mod", CancellationToken::new())
            .await
            .expect("valid install succeeds");
        assert!(
            !tmp_dir.exists(),
            "empty .rainstaller/tmp must be removed after successful install"
        );

        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "bad-mod", CancellationToken::new())
            .await
            .expect_err("corrupt archive must fail extract");
        assert!(matches!(err, AppError::Archive(_)), "got {err:?}");
        assert!(
            !tmp_dir.exists(),
            "empty .rainstaller/tmp must be removed after failed extract"
        );
    }

    #[tokio::test]
    async fn disable_all_mods_stashes_in_reverse_topo_order_and_saves_snapshot() {
        let h = setup_harness().await;
        let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
        let lib_zip = make_zip(&[("plugins/lib.dll", b"lib")]);
        let plug_zip = make_zip(&[("plugins/plug.dll", b"plug")]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/lib.zip".into(), lib_zip.clone()),
            ("/plug.zip".into(), plug_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla".into(),
            catalog_name: "Vanilla".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "fw",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "lib",
                    "1.0.0",
                    Some("library"),
                    vec!["fw"],
                    format!("http://{}/lib.zip", srv.addr),
                    &lib_zip,
                    vec![],
                ),
                make_archive_mod(
                    "plug",
                    "1.0.0",
                    Some("plugin"),
                    vec!["lib"],
                    format!("http://{}/plug.zip", srv.addr),
                    &plug_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "plug", CancellationToken::new())
            .await
            .expect("install chain");
        assert!(h.game_path.join("core/fw.dll").exists());
        assert!(h.game_path.join("plugins/lib.dll").exists());
        assert!(h.game_path.join("plugins/plug.dll").exists());

        let disabled = h
            .engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable_all_mods");
        assert_eq!(disabled, vec!["plug", "lib", "fw"]);

        assert!(!h.game_path.join("core/fw.dll").exists());
        assert!(!h.game_path.join("plugins/lib.dll").exists());
        assert!(!h.game_path.join("plugins/plug.dll").exists());

        let st = h.state_store.load().await.expect("load state");
        let gs = &st.games[GAME_ID];
        assert!(gs.mods.values().all(|m| !m.enabled));
        let snap_set: HashSet<&str> = gs.vanilla_snapshot.iter().map(String::as_str).collect();
        assert_eq!(snap_set, HashSet::from(["fw", "lib", "plug"]));
    }

    #[tokio::test]
    async fn disable_all_mods_when_none_enabled_preserves_existing_snapshot() {
        let h = setup_harness().await;
        let mod_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), mod_zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla-noop".into(),
            catalog_name: "Vanilla Noop".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &mod_zip,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install");
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("first disable_all");

        let second = h
            .engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("second disable_all must be no-op");
        assert!(second.is_empty());

        let st = h.state_store.load().await.expect("load state");
        assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["a"]);
    }

    #[tokio::test]
    async fn restore_vanilla_snapshot_enables_in_topo_order_skips_uninstalled_and_clears_snapshot()
    {
        let h = setup_harness().await;
        let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
        let lib_zip = make_zip(&[("plugins/lib.dll", b"lib")]);
        let plug_zip = make_zip(&[("plugins/plug.dll", b"plug")]);
        let solo_zip = make_zip(&[("plugins/solo.dll", b"solo")]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/lib.zip".into(), lib_zip.clone()),
            ("/plug.zip".into(), plug_zip.clone()),
            ("/solo.zip".into(), solo_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla-restore".into(),
            catalog_name: "Vanilla Restore".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "fw",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "lib",
                    "1.0.0",
                    Some("library"),
                    vec!["fw"],
                    format!("http://{}/lib.zip", srv.addr),
                    &lib_zip,
                    vec![],
                ),
                make_archive_mod(
                    "plug",
                    "1.0.0",
                    Some("plugin"),
                    vec!["lib"],
                    format!("http://{}/plug.zip", srv.addr),
                    &plug_zip,
                    vec![],
                ),
                make_archive_mod(
                    "solo",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/solo.zip", srv.addr),
                    &solo_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "plug", CancellationToken::new())
            .await
            .expect("install chain");
        h.engine
            .install_mod(&cat, GAME_ID, "solo", CancellationToken::new())
            .await
            .expect("install solo");
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable all");

        // Simulate a stale/uninstalled entry remaining in vanilla_snapshot plus an uninstalled mod.
        h.engine
            .uninstall_mod(GAME_ID, "solo", false, false, CancellationToken::new())
            .await
            .expect("uninstall solo");
        h.state_store
            .update(|s| {
                s.ensure_game(GAME_ID)
                    .vanilla_snapshot
                    .push("ghost-uninstalled".into());
                Ok(())
            })
            .await
            .expect("inject ghost");

        let restored = h
            .engine
            .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
            .await
            .expect("restore snapshot");
        assert_eq!(restored, vec!["fw", "lib", "plug"]);

        assert!(h.game_path.join("core/fw.dll").exists());
        assert!(h.game_path.join("plugins/lib.dll").exists());
        assert!(h.game_path.join("plugins/plug.dll").exists());

        let st = h.state_store.load().await.expect("load state");
        let gs = &st.games[GAME_ID];
        assert!(gs.vanilla_snapshot.is_empty());
        assert!(gs.mods["fw"].enabled);
        assert!(gs.mods["lib"].enabled);
        assert!(gs.mods["plug"].enabled);
    }

    #[tokio::test]
    async fn manual_enable_uninstall_and_folder_change_maintain_vanilla_snapshot() {
        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
        let srv = start_server(vec![
            ("/a.zip".into(), a_zip.clone()),
            ("/b.zip".into(), b_zip.clone()),
        ])
        .await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla-hygiene".into(),
            catalog_name: "Vanilla Hygiene".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "a",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/a.zip", srv.addr),
                    &a_zip,
                    vec![],
                ),
                make_archive_mod(
                    "b",
                    "1.0.0",
                    Some("plugin"),
                    vec![],
                    format!("http://{}/b.zip", srv.addr),
                    &b_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        h.engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect("install b");

        // 1. Uninstall prunes only that mod from vanilla_snapshot.
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable all");
        h.engine
            .uninstall_mod(GAME_ID, "a", false, false, CancellationToken::new())
            .await
            .expect("uninstall a");
        let st = h.state_store.load().await.expect("state after uninstall a");
        assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["b"]);

        // 2. Manual enable clears vanilla_snapshot.
        h.engine
            .enable_mod(Some(&cat), GAME_ID, "b", false, CancellationToken::new())
            .await
            .expect("manual enable b");
        let st = h.state_store.load().await.expect("state after enable b");
        assert!(st.games[GAME_ID].vanilla_snapshot.is_empty());

        // 3. set_game_folder clears vanilla_snapshot.
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable all again");
        assert_eq!(
            h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
            vec!["b"]
        );
        let alt_dir = TempDir::new().expect("alt game dir");
        h.engine
            .set_game_folder(GAME_ID, alt_dir.path().to_path_buf())
            .await
            .expect("set_game_folder");
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );

        // 4. reset_game_folder clears vanilla_snapshot.
        h.state_store
            .update(|s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = vec!["b".into()];
                Ok(())
            })
            .await
            .expect("seed snapshot");
        h.engine
            .reset_game_folder(GAME_ID)
            .await
            .expect("reset_game_folder");
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );
    }

    #[tokio::test]
    async fn restore_vanilla_snapshot_enforces_guards_and_preserves_snapshot_on_error() {
        let h = setup_harness().await;
        let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
        let srv = start_server(vec![
            ("/fw.zip".into(), fw_zip.clone()),
            ("/a.zip".into(), a_zip.clone()),
            ("/b.zip".into(), b_zip.clone()),
        ])
        .await;
        let mut cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla-guards".into(),
            catalog_name: "Vanilla Guards".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![
                make_archive_mod(
                    "fw",
                    "1.0.0",
                    Some("framework"),
                    vec![],
                    format!("http://{}/fw.zip", srv.addr),
                    &fw_zip,
                    vec![],
                ),
                make_archive_mod(
                    "a",
                    "1.0.0",
                    Some("plugin"),
                    vec!["fw"],
                    format!("http://{}/a.zip", srv.addr),
                    &a_zip,
                    vec![],
                ),
                make_archive_mod(
                    "b",
                    "1.0.0",
                    Some("plugin"),
                    vec!["fw"],
                    format!("http://{}/b.zip", srv.addr),
                    &b_zip,
                    vec![],
                ),
            ],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        h.engine
            .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
            .await
            .expect("install b");
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable all");

        // 1. Symmetric conflict added in updated catalog blames the conflicting mod (not fw/game_id).
        cat.mods[1].conflicts = vec!["b".into()];
        let err = h
            .engine
            .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
            .await
            .expect_err("conflicting snapshot must fail");
        assert!(
            matches!(
                err,
                AppError::ModConflict {
                    ref mod_id,
                    ref conflict_ids
                } if mod_id == "a" && conflict_ids == &vec!["b".to_string()]
            ),
            "got {err:?}"
        );
        assert_eq!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .len(),
            3,
            "snapshot must remain intact after failed restore"
        );
        cat.mods[1].conflicts.clear();

        // 2. minAppVersion guard rejects restore and preserves snapshot.
        cat.mods[2].requires_app_update = true;
        cat.mods[2].min_app_version = Some("9.9.9".into());
        let err = h
            .engine
            .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
            .await
            .expect_err("minAppVersion guard must reject");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
        cat.mods[2].requires_app_update = false;
        cat.mods[2].min_app_version = None;

        // 3. Missing disabled payload fails atomically and preserves snapshot.
        let b_disabled = disabled_mod_dir(&h.game_path, "b").join("plugins/b.dll");
        fs::remove_file(&b_disabled).expect("remove disabled payload");
        let err = h
            .engine
            .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
            .await
            .expect_err("missing payload must fail");
        assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");
        assert!(
            !h.game_path.join("core/fw.dll").exists(),
            "failed restore must not partially deploy fw"
        );
        assert_eq!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .len(),
            3
        );
    }

    #[tokio::test]
    async fn disable_all_mods_on_deleted_folder_clears_orphans_and_snapshot() {
        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "vanilla-deleted".into(),
            catalog_name: "Vanilla Deleted".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &a_zip,
                vec![],
            )],
        };

        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        fs::remove_dir_all(&h.game_path).expect("delete game folder");

        let cleared = h
            .engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable_all on missing folder clears orphans");
        assert_eq!(cleared, vec!["a"]);
        let st = h.state_store.load().await.expect("load state");
        let gs = &st.games[GAME_ID];
        assert!(gs.mods.is_empty());
        assert!(gs.vanilla_snapshot.is_empty());
    }

    fn make_loadout_catalog(mods: Vec<Mod>) -> Catalog {
        Catalog {
            schema_version: 2,
            catalog_id: "loadout-test".into(),
            catalog_name: "Loadout Test".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![base_game()],
            mods,
        }
    }

    #[tokio::test]
    async fn apply_loadout_full_flow_preserves_extras_and_orders_ops() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let extra_base_zip = make_zip(&[("plugins/extra_base.dll", b"eb")]);
        let extra_dep_zip = make_zip(&[("plugins/extra_dep.dll", b"ed")]);
        let miss_base_zip = make_zip(&[("plugins/miss_base.dll", b"mb")]);
        let miss_plugin_zip = make_zip(&[("plugins/miss_plugin.dll", b"mp")]);
        let upd_on_v1 = make_zip(&[("plugins/upd_on.dll", b"uon-v1")]);
        let upd_on_v2 = make_zip(&[("plugins/upd_on.dll", b"uon-v2")]);
        let upd_off_v1 = make_zip(&[("plugins/upd_off.dll", b"uoff-v1")]);
        let upd_off_v2 = make_zip(&[("plugins/upd_off.dll", b"uoff-v2")]);
        let cur_off_zip = make_zip(&[("plugins/cur_off.dll", b"coff")]);
        let cur_on_zip = make_zip(&[("plugins/cur_on.dll", b"con")]);

        let srv = start_server(vec![
            ("/extra_base.zip".into(), extra_base_zip.clone()),
            ("/extra_dep.zip".into(), extra_dep_zip.clone()),
            ("/miss_base.zip".into(), miss_base_zip.clone()),
            ("/miss_plugin.zip".into(), miss_plugin_zip.clone()),
            ("/upd_on_v1.zip".into(), upd_on_v1.clone()),
            ("/upd_on_v2.zip".into(), upd_on_v2.clone()),
            ("/upd_off_v1.zip".into(), upd_off_v1.clone()),
            ("/upd_off_v2.zip".into(), upd_off_v2.clone()),
            ("/cur_off.zip".into(), cur_off_zip.clone()),
            ("/cur_on.zip".into(), cur_on_zip.clone()),
        ])
        .await;

        let url = |p: &str| format!("http://{}{p}", srv.addr);
        let cat_v1 = make_loadout_catalog(vec![
            make_archive_mod(
                "extra_base",
                "1.0.0",
                Some("framework"),
                vec![],
                url("/extra_base.zip"),
                &extra_base_zip,
                vec![],
            ),
            make_archive_mod(
                "extra_dep",
                "1.0.0",
                Some("plugin"),
                vec!["extra_base"],
                url("/extra_dep.zip"),
                &extra_dep_zip,
                vec![],
            ),
            make_archive_mod(
                "upd_on",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/upd_on_v1.zip"),
                &upd_on_v1,
                vec![],
            ),
            make_archive_mod(
                "upd_off",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/upd_off_v1.zip"),
                &upd_off_v1,
                vec![],
            ),
            make_archive_mod(
                "cur_off",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/cur_off.zip"),
                &cur_off_zip,
                vec![],
            ),
            make_archive_mod(
                "cur_on",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/cur_on.zip"),
                &cur_on_zip,
                vec![],
            ),
        ]);

        for id in ["extra_dep", "upd_on", "upd_off", "cur_off", "cur_on"] {
            h.engine
                .install_mod(&cat_v1, GAME_ID, id, CancellationToken::new())
                .await
                .unwrap_or_else(|e| panic!("install {id}: {e}"));
        }
        for id in ["upd_off", "cur_off"] {
            h.engine
                .disable_mod(GAME_ID, id, false, CancellationToken::new())
                .await
                .unwrap_or_else(|e| panic!("disable {id}: {e}"));
        }

        let cat_v2 = make_loadout_catalog(vec![
            make_archive_mod(
                "miss_base",
                "1.0.0",
                Some("framework"),
                vec![],
                url("/miss_base.zip"),
                &miss_base_zip,
                vec![],
            ),
            make_archive_mod(
                "miss_plugin",
                "1.0.0",
                Some("plugin"),
                vec!["miss_base"],
                url("/miss_plugin.zip"),
                &miss_plugin_zip,
                vec![],
            ),
            make_archive_mod(
                "upd_on",
                "2.0.0",
                Some("plugin"),
                vec![],
                url("/upd_on_v2.zip"),
                &upd_on_v2,
                vec![],
            ),
            make_archive_mod(
                "upd_off",
                "2.0.0",
                Some("plugin"),
                vec![],
                url("/upd_off_v2.zip"),
                &upd_off_v2,
                vec![],
            ),
            make_archive_mod(
                "cur_off",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/cur_off.zip"),
                &cur_off_zip,
                vec![],
            ),
            make_archive_mod(
                "cur_on",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/cur_on.zip"),
                &cur_on_zip,
                vec![],
            ),
        ]);

        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec![
                "miss_plugin".into(),
                "upd_on".into(),
                "upd_off".into(),
                "cur_off".into(),
                "cur_on".into(),
            ],
        };
        let state = h.state_store.load().await.expect("load state");
        let plan = plan_loadout(&code, &cat_v2, &state, false);
        assert!(plan.can_apply());

        let mut rx = h.engine.subscribe_events();
        let res = h
            .engine
            .apply_loadout(&cat_v2, &plan, CancellationToken::new())
            .await
            .expect("apply_loadout");

        assert_eq!(res.disabled, vec!["extra_dep", "extra_base"]);
        assert_eq!(res.installed, vec!["miss_base", "miss_plugin"]);
        assert_eq!(res.updated, vec!["upd_off", "upd_on"]);
        assert_eq!(res.enabled, vec!["cur_off"]);

        let mut saw_done = false;
        let mut saw_state = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                CoreEvent::LoadoutProgress { stage, .. } if stage == "done" => saw_done = true,
                CoreEvent::StateChanged { game_id } if game_id == GAME_ID => saw_state = true,
                _ => {}
            }
        }
        assert!(saw_done, "expected done LoadoutProgress event");
        assert!(saw_state, "expected StateChanged event");

        let after = h.state_store.load().await.expect("state after");
        let gs = &after.games[GAME_ID];
        // Zero mods uninstalled: disabled extras remain in state with enabled == false.
        for extra in ["extra_base", "extra_dep"] {
            let m = gs.mods.get(extra).expect("extra must not be uninstalled");
            assert!(!m.enabled, "{extra} should be disabled");
        }
        for target in ["miss_base", "miss_plugin", "cur_off", "cur_on"] {
            assert!(gs.mods[target].enabled, "{target} should be enabled");
        }
        for updated in ["upd_on", "upd_off"] {
            assert_eq!(gs.mods[updated].version, "2.0.0");
            assert!(gs.mods[updated].enabled, "{updated} should be enabled");
        }
        assert_eq!(
            fs::read(h.game_path.join("plugins/upd_on.dll")).expect("upd_on"),
            b"uon-v2"
        );
        assert_eq!(
            fs::read(h.game_path.join("plugins/upd_off.dll")).expect("upd_off"),
            b"uoff-v2"
        );
        assert!(!h.game_path.join("plugins/extra_dep.dll").exists());
        assert!(!h.game_path.join("plugins/extra_base.dll").exists());
        assert_tmp_clean(&h.game_path);

        let re_plan = plan_loadout(&code, &cat_v2, &after, false);
        assert_eq!(re_plan.change_count(), 0);
    }

    #[tokio::test]
    async fn apply_loadout_keep_extra_mods_disables_only_conflicts_and_dependents() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let keep_zip = make_zip(&[("plugins/keep.dll", b"keep")]);
        let bad_zip = make_zip(&[("plugins/bad.dll", b"bad")]);
        let child_zip = make_zip(&[("plugins/child.dll", b"child")]);
        let target_zip = make_zip(&[("plugins/target.dll", b"target")]);

        let srv = start_server(vec![
            ("/keep.zip".into(), keep_zip.clone()),
            ("/bad.zip".into(), bad_zip.clone()),
            ("/child.zip".into(), child_zip.clone()),
            ("/target.zip".into(), target_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);

        let mut target_mod = make_archive_mod(
            "target",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/target.zip"),
            &target_zip,
            vec![],
        );
        target_mod.conflicts = vec!["bad_extra".into()];
        let mut bad_mod = make_archive_mod(
            "bad_extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/bad.zip"),
            &bad_zip,
            vec![],
        );
        bad_mod.conflicts = vec!["target".into()];

        let cat = make_loadout_catalog(vec![
            make_archive_mod(
                "keep_me",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/keep.zip"),
                &keep_zip,
                vec![],
            ),
            bad_mod,
            make_archive_mod(
                "bad_child",
                "1.0.0",
                Some("plugin"),
                vec!["bad_extra"],
                url("/child.zip"),
                &child_zip,
                vec![],
            ),
            target_mod,
        ]);

        h.engine
            .install_mod(&cat, GAME_ID, "keep_me", CancellationToken::new())
            .await
            .expect("install keep_me");
        h.engine
            .install_mod(&cat, GAME_ID, "bad_child", CancellationToken::new())
            .await
            .expect("install bad_child");

        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["target".into()],
        };
        let state = h.state_store.load().await.expect("load state");
        let plan = plan_loadout(&code, &cat, &state, true);
        let res = h
            .engine
            .apply_loadout(&cat, &plan, CancellationToken::new())
            .await
            .expect("apply_loadout keep_extra");

        assert_eq!(res.disabled, vec!["bad_child", "bad_extra"]);
        assert_eq!(res.installed, vec!["target"]);

        let gs = &h.state_store.load().await.expect("state").games[GAME_ID];
        assert!(gs.mods["keep_me"].enabled);
        assert!(!gs.mods["bad_extra"].enabled);
        assert!(!gs.mods["bad_child"].enabled);
        assert!(gs.mods["target"].enabled);
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn apply_loadout_missing_game_folder_fails_before_mutating_state() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        // Case A: unset folder.
        let h_unset = setup_harness().await;
        let mut cfg = h_unset.cfg_store.load().await.expect("load cfg");
        cfg.game_folders.clear();
        h_unset.cfg_store.save(&cfg).await.expect("save cfg");

        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
        let cat = make_loadout_catalog(vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &a_zip,
            vec![],
        )]);
        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        };
        let plan = plan_loadout(
            &code,
            &cat,
            &h_unset.state_store.load().await.unwrap(),
            false,
        );
        let err = h_unset
            .engine
            .apply_loadout(&cat, &plan, CancellationToken::new())
            .await
            .expect_err("unset folder must fail");
        assert!(
            matches!(err, AppError::GameExeMissing { .. }),
            "got {err:?}"
        );
        assert!(h_unset.state_store.load().await.unwrap().games.is_empty());

        // Case B: previously deployed folder deleted from disk.
        let h_del = setup_harness().await;
        let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
        let srv2 = start_server(vec![
            ("/a.zip".into(), a_zip.clone()),
            ("/extra.zip".into(), extra_zip.clone()),
        ])
        .await;
        let cat2 = make_loadout_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv2.addr),
                &a_zip,
                vec![],
            ),
            make_archive_mod(
                "extra",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/extra.zip", srv2.addr),
                &extra_zip,
                vec![],
            ),
        ]);
        h_del
            .engine
            .install_mod(&cat2, GAME_ID, "extra", CancellationToken::new())
            .await
            .expect("install extra");
        h_del
            .state_store
            .update(|s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
                Ok(())
            })
            .await
            .expect("seed snap");
        let plan2 = plan_loadout(
            &code,
            &cat2,
            &h_del.state_store.load().await.unwrap(),
            false,
        );
        fs::remove_dir_all(&h_del.game_path).expect("delete game folder");

        let err = h_del
            .engine
            .apply_loadout(&cat2, &plan2, CancellationToken::new())
            .await
            .expect_err("deleted folder must fail");
        assert!(
            matches!(err, AppError::GameExeMissing { .. }),
            "got {err:?}"
        );
        let gs = &h_del.state_store.load().await.unwrap().games[GAME_ID];
        assert!(gs.mods["extra"].enabled, "extra must stay untouched");
        assert_eq!(gs.vanilla_snapshot, vec!["extra"]);
    }

    #[tokio::test]
    async fn apply_loadout_clears_vanilla_snapshot_only_when_state_changes() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let a_v1 = make_zip(&[("plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("plugins/a.dll", b"a-v2")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
        let srv = start_server(vec![
            ("/a_v1.zip".into(), a_v1.clone()),
            ("/a_v2.zip".into(), a_v2.clone()),
            ("/b.zip".into(), b_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);
        let cat_v1 = make_loadout_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/a_v1.zip"),
                &a_v1,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/b.zip"),
                &b_zip,
                vec![],
            ),
        ]);
        let cat_v2 = make_loadout_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec![],
                url("/a_v2.zip"),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/b.zip"),
                &b_zip,
                vec![],
            ),
        ]);

        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");
        h.engine
            .install_mod(&cat_v1, GAME_ID, "b", CancellationToken::new())
            .await
            .expect("install b");

        let seed_snap = |snap: Vec<&str>| {
            let ss = h.state_store.clone();
            let snap: Vec<String> = snap.into_iter().map(str::to_string).collect();
            async move {
                ss.update(move |s| {
                    s.ensure_game(GAME_ID).vanilla_snapshot = snap;
                    Ok(())
                })
                .await
                .expect("seed snap");
            }
        };

        // 1. No-op apply (change_count == 0) preserves vanilla_snapshot.
        seed_snap(vec!["a", "b"]).await;
        let noop_code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into(), "b".into()],
        };
        let noop_plan = plan_loadout(
            &noop_code,
            &cat_v1,
            &h.state_store.load().await.unwrap(),
            false,
        );
        assert_eq!(noop_plan.change_count(), 0);
        h.engine
            .apply_loadout(&cat_v1, &noop_plan, CancellationToken::new())
            .await
            .expect("noop apply");
        assert_eq!(
            h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
            vec!["a", "b"]
        );

        // 2. Disable-only apply clears vanilla_snapshot.
        let dis_code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        };
        let dis_plan = plan_loadout(
            &dis_code,
            &cat_v1,
            &h.state_store.load().await.unwrap(),
            false,
        );
        assert_eq!(dis_plan.disable.len(), 1);
        assert_eq!(dis_plan.change_count(), 1);
        let res = h
            .engine
            .apply_loadout(&cat_v1, &dis_plan, CancellationToken::new())
            .await
            .expect("disable-only apply");
        assert_eq!(res.disabled, vec!["b"]);
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );

        // 3. Update-only apply clears vanilla_snapshot.
        seed_snap(vec!["a"]).await;
        let upd_plan = plan_loadout(
            &dis_code,
            &cat_v2,
            &h.state_store.load().await.unwrap(),
            false,
        );
        assert_eq!(upd_plan.update_and_enable.len(), 1);
        assert_eq!(upd_plan.change_count(), 1);
        let res = h
            .engine
            .apply_loadout(&cat_v2, &upd_plan, CancellationToken::new())
            .await
            .expect("update-only apply");
        assert_eq!(res.updated, vec!["a"]);
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );

        // 4. Full apply clears vanilla_snapshot.
        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect("disable all");
        assert!(
            !h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );
        let full_plan = plan_loadout(
            &noop_code,
            &cat_v2,
            &h.state_store.load().await.unwrap(),
            false,
        );
        h.engine
            .apply_loadout(&cat_v2, &full_plan, CancellationToken::new())
            .await
            .expect("full apply");
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID]
                .vanilla_snapshot
                .is_empty()
        );
    }

    #[tokio::test]
    async fn apply_loadout_cancel_mid_apply_is_clean_and_reapply_is_idempotent() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b")]);

        let fast_srv = start_server(vec![
            ("/extra.zip".into(), extra_zip.clone()),
            ("/a.zip".into(), a_zip.clone()),
            ("/b.zip".into(), b_zip.clone()),
        ])
        .await;
        let slow_srv =
            start_slow_server("/b.zip".into(), 256 * 1024, Duration::from_millis(25)).await;

        let cat_slow = make_loadout_catalog(vec![
            make_archive_mod(
                "extra",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/extra.zip", fast_srv.addr),
                &extra_zip,
                vec![],
            ),
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", fast_srv.addr),
                &a_zip,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/b.zip", slow_srv.addr),
                &b_zip,
                vec![],
            ),
        ]);
        let cat_fast = make_loadout_catalog(vec![
            make_archive_mod(
                "extra",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/extra.zip", fast_srv.addr),
                &extra_zip,
                vec![],
            ),
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", fast_srv.addr),
                &a_zip,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/b.zip", fast_srv.addr),
                &b_zip,
                vec![],
            ),
        ]);

        h.engine
            .install_mod(&cat_fast, GAME_ID, "extra", CancellationToken::new())
            .await
            .expect("install extra");
        h.state_store
            .update(|s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
                Ok(())
            })
            .await
            .expect("seed snapshot");

        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into(), "b".into()],
        };
        let plan = plan_loadout(
            &code,
            &cat_slow,
            &h.state_store.load().await.unwrap(),
            false,
        );
        let cancel = CancellationToken::new();
        let cancel_trigger = cancel.clone();
        let mut rx = h.engine.subscribe_events();
        let watcher = tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                if matches!(
                    ev,
                    CoreEvent::LoadoutProgress {
                        mod_id: Some(ref id),
                        ref stage,
                        ..
                    } if id == "b" && stage == "installing"
                ) {
                    cancel_trigger.cancel();
                    break;
                }
            }
        });

        let err = h
            .engine
            .apply_loadout(&cat_slow, &plan, cancel)
            .await
            .expect_err("mid-apply cancel must fail");
        watcher.await.expect("watcher");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert_tmp_clean(&h.game_path);

        let mid = h.state_store.load().await.expect("mid state");
        let mid_gs = &mid.games[GAME_ID];
        assert!(!mid_gs.mods["extra"].enabled);
        assert!(mid_gs.mods["a"].enabled);
        assert!(!mid_gs.mods.contains_key("b"));
        assert!(
            mid_gs.vanilla_snapshot.is_empty(),
            "partial apply must clear vanilla_snapshot"
        );

        let re_plan = plan_loadout(&code, &cat_fast, &mid, false);
        assert_eq!(re_plan.install_and_enable, vec!["b"]);
        assert!(re_plan.disable.is_empty());
        let res = h
            .engine
            .apply_loadout(&cat_fast, &re_plan, CancellationToken::new())
            .await
            .expect("re-apply after cancel");
        assert_eq!(res.installed, vec!["b"]);
        assert!(res.disabled.is_empty());

        let done_state = h.state_store.load().await.expect("done state");
        let done_plan = plan_loadout(&code, &cat_fast, &done_state, false);
        assert_eq!(done_plan.change_count(), 0);
        assert!(!done_state.games[GAME_ID].mods["extra"].enabled);
        assert!(done_state.games[GAME_ID].mods["a"].enabled);
        assert!(done_state.games[GAME_ID].mods["b"].enabled);
    }

    #[tokio::test]
    async fn apply_loadout_rejects_blocker_plans_before_touching_disk() {
        use crate::loadout::{
            LoadoutCode, LoadoutConflictPair, LoadoutUnsupportedItem, plan_loadout,
        };

        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
        let cat = make_loadout_catalog(vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &a_zip,
            vec![],
        )]);

        h.state_store
            .update(|s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = vec!["sentinel".into()];
                Ok(())
            })
            .await
            .expect("seed sentinel");

        let base_plan = plan_loadout(
            &LoadoutCode {
                game_id: GAME_ID.into(),
                mod_ids: vec!["a".into()],
            },
            &cat,
            &h.state_store.load().await.unwrap(),
            false,
        );

        let mut conflict_plan = base_plan.clone();
        conflict_plan.internal_conflicts = vec![LoadoutConflictPair {
            mod_a: "a".into(),
            mod_b: "b".into(),
        }];
        let err = h
            .engine
            .apply_loadout(&cat, &conflict_plan, CancellationToken::new())
            .await
            .expect_err("internal_conflicts must fail");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

        let mut unsupported_plan = base_plan.clone();
        unsupported_plan.unsupported_targets = vec![LoadoutUnsupportedItem {
            mod_id: "a".into(),
            reason: "unsupported strategy".into(),
        }];
        let err = h
            .engine
            .apply_loadout(&cat, &unsupported_plan, CancellationToken::new())
            .await
            .expect_err("unsupported_targets must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

        let mut no_game_plan = base_plan.clone();
        no_game_plan.game_in_catalog = false;
        let err = h
            .engine
            .apply_loadout(&cat, &no_game_plan, CancellationToken::new())
            .await
            .expect_err("!game_in_catalog must fail");
        assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");

        let mut empty_targets_plan = base_plan;
        empty_targets_plan.target_mod_ids.clear();
        let err = h
            .engine
            .apply_loadout(&cat, &empty_targets_plan, CancellationToken::new())
            .await
            .expect_err("empty target_mod_ids must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

        assert!(!h.game_path.join("plugins/a.dll").exists());
        assert_eq!(
            h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
            vec!["sentinel"]
        );
    }

    #[tokio::test]
    async fn apply_loadout_rejects_stale_plan_after_catalog_marks_target_unsupported() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![
            ("/extra.zip".into(), extra_zip.clone()),
            ("/a.zip".into(), a_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);
        let cat = make_loadout_catalog(vec![
            make_archive_mod(
                "extra",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/extra.zip"),
                &extra_zip,
                vec![],
            ),
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/a.zip"),
                &a_zip,
                vec![],
            ),
        ]);

        h.engine
            .install_mod(&cat, GAME_ID, "extra", CancellationToken::new())
            .await
            .expect("install extra");
        h.state_store
            .update(|s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
                Ok(())
            })
            .await
            .expect("seed snapshot");

        let plan = plan_loadout(
            &LoadoutCode {
                game_id: GAME_ID.into(),
                mod_ids: vec!["a".into()],
            },
            &cat,
            &h.state_store.load().await.unwrap(),
            false,
        );
        assert!(plan.can_apply());
        assert_eq!(plan.disable.len(), 1);
        assert!(plan.unsupported_targets.is_empty());

        let mut cat_unsupported = cat.clone();
        cat_unsupported.mods[1].unsupported_strategy = true;
        let err = h
            .engine
            .apply_loadout(&cat_unsupported, &plan, CancellationToken::new())
            .await
            .expect_err("stale plan with unsupported_strategy must fail before disabling");
        assert!(
            matches!(err, AppError::Validation { ref message, .. } if message.contains("unsupported install strategy")),
            "got {err:?}"
        );
        let gs = &h.state_store.load().await.unwrap().games[GAME_ID];
        assert!(gs.mods["extra"].enabled);
        assert!(!h.game_path.join("plugins/a.dll").exists());
        assert_eq!(gs.vanilla_snapshot, vec!["extra"]);

        let mut cat_min_app = cat;
        cat_min_app.mods[1].requires_app_update = true;
        cat_min_app.mods[1].min_app_version = Some("9.9.9".into());
        let err = h
            .engine
            .apply_loadout(&cat_min_app, &plan, CancellationToken::new())
            .await
            .expect_err("stale plan with requires_app_update must fail before disabling");
        assert!(
            matches!(err, AppError::Validation { ref message, .. } if message.contains("9.9.9")),
            "got {err:?}"
        );
        let gs = &h.state_store.load().await.unwrap().games[GAME_ID];
        assert!(gs.mods["extra"].enabled);
        assert!(!h.game_path.join("plugins/a.dll").exists());
        assert_eq!(gs.vanilla_snapshot, vec!["extra"]);
    }

    #[tokio::test]
    async fn apply_loadout_upgrades_stale_conflict_edge_alongside_target_mod() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let a_v1_zip = make_zip(&[("plugins/a.dll", b"a-v1")]);
        let a_v2_zip = make_zip(&[("plugins/a.dll", b"a-v2")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b-v1")]);
        let srv = start_server(vec![
            ("/a_v1.zip".into(), a_v1_zip.clone()),
            ("/a_v2.zip".into(), a_v2_zip.clone()),
            ("/b.zip".into(), b_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);
        let mut a_v1 = make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/a_v1.zip"),
            &a_v1_zip,
            vec![],
        );
        a_v1.conflicts = vec!["b".into()];
        let cat_v1 = make_loadout_catalog(vec![
            a_v1,
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/b.zip"),
                &b_zip,
                vec![],
            ),
        ]);
        let cat_v2 = make_loadout_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec![],
                url("/a_v2.zip"),
                &a_v2_zip,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                url("/b.zip"),
                &b_zip,
                vec![],
            ),
        ]);
        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into(), "b".into()],
        };

        // Case 1: A@v1 (enabled, conflicts: ["b"]) upgrades to A@v2 (conflicts: []) while B is newly installed.
        let h1 = setup_harness().await;
        h1.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a@v1");

        // Single-mod install outside apply_loadout must still reject stale installed conflict edges.
        let conflict_err = h1
            .engine
            .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
            .await
            .expect_err("single-mod install must keep respecting stale installed conflict edge");
        assert!(
            matches!(conflict_err, AppError::ModConflict { .. }),
            "expected ModConflict, got {conflict_err:?}"
        );

        let plan1 = plan_loadout(&code, &cat_v2, &h1.state_store.load().await.unwrap(), false);
        assert!(plan1.can_apply());
        assert!(plan1.internal_conflicts.is_empty());
        assert!(plan1.disable.is_empty());

        let res1 = h1
            .engine
            .apply_loadout(&cat_v2, &plan1, CancellationToken::new())
            .await
            .expect("apply_loadout must ignore stale conflict edge on upgraded target mod");
        assert_eq!(res1.updated, vec!["a"]);
        assert_eq!(res1.installed, vec!["b"]);
        let gs1 = &h1.state_store.load().await.unwrap().games[GAME_ID];
        assert_eq!(gs1.mods["a"].version, "2.0.0");
        assert!(gs1.mods["a"].enabled);
        assert!(gs1.mods["a"].conflicts.is_empty());
        assert!(gs1.mods["b"].enabled);
        assert!(h1.game_path.join("plugins/a.dll").exists());
        assert!(h1.game_path.join("plugins/b.dll").exists());

        // Case 2: Both A@v1 (with stale conflicts: ["b"]) and B@v1 are already installed & enabled.
        let h2 = setup_harness().await;
        h2.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a@v1");
        h2.engine
            .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
            .await
            .expect_err("sanity: stale conflict still blocks b");
        h2.state_store
            .update(|s| {
                s.ensure_game(GAME_ID)
                    .mods
                    .get_mut("a")
                    .unwrap()
                    .conflicts
                    .clear();
                Ok(())
            })
            .await
            .expect("temporarily clear conflict to install b");
        h2.engine
            .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
            .await
            .expect("install b@v1");
        h2.state_store
            .update(|s| {
                s.ensure_game(GAME_ID).mods.get_mut("a").unwrap().conflicts = vec!["b".into()];
                Ok(())
            })
            .await
            .expect("restore stale conflict on installed a@v1");

        let plan2 = plan_loadout(&code, &cat_v2, &h2.state_store.load().await.unwrap(), false);
        assert!(plan2.can_apply());
        assert!(plan2.internal_conflicts.is_empty());
        assert!(plan2.disable.is_empty());

        let res2 = h2
            .engine
            .apply_loadout(&cat_v2, &plan2, CancellationToken::new())
            .await
            .expect("apply_loadout must succeed when both target mods are installed and enabled");
        assert_eq!(res2.updated, vec!["a"]);
        assert!(res2.installed.is_empty());
        let gs2 = &h2.state_store.load().await.unwrap().games[GAME_ID];
        assert_eq!(gs2.mods["a"].version, "2.0.0");
        assert!(gs2.mods["a"].enabled);
        assert!(gs2.mods["a"].conflicts.is_empty());
        assert!(gs2.mods["b"].enabled);
    }

    #[tokio::test]
    async fn apply_loadout_deduplicates_plan_ids_and_emits_mod_names() {
        use crate::loadout::{LoadoutCode, LoadoutDisableItem, LoadoutDisableReason, plan_loadout};

        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
        let srv = start_server(vec![
            ("/a.zip".into(), a_zip.clone()),
            ("/extra.zip".into(), extra_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);

        let mut mod_a = make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/a.zip"),
            &a_zip,
            vec![],
        );
        mod_a.name = "Fancy Alpha".into();
        let mod_extra = make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/extra.zip"),
            &extra_zip,
            vec![],
        );
        let cat = make_loadout_catalog(vec![mod_a, mod_extra]);

        h.engine
            .install_mod(&cat, GAME_ID, "extra", CancellationToken::new())
            .await
            .expect("install extra");

        let mut plan = plan_loadout(
            &LoadoutCode {
                game_id: GAME_ID.into(),
                mod_ids: vec!["a".into()],
            },
            &cat,
            &h.state_store.load().await.unwrap(),
            false,
        );
        // Inject duplicate target & disable IDs into the plan.
        plan.target_mod_ids.push("a".into());
        plan.disable.push(LoadoutDisableItem {
            mod_id: "extra".into(),
            reason: LoadoutDisableReason::ExtraMod,
        });

        let mut rx = h.engine.subscribe_events();
        let res = h
            .engine
            .apply_loadout(&cat, &plan, CancellationToken::new())
            .await
            .expect("apply_loadout with duplicate IDs");

        assert_eq!(res.disabled, vec!["extra"]);
        assert_eq!(res.installed, vec!["a"]);

        let mut saw_named_install = false;
        while let Ok(ev) = rx.try_recv() {
            if let CoreEvent::LoadoutProgress {
                stage,
                total,
                message,
                ..
            } = ev
                && stage == "installing"
            {
                assert_eq!(total, 2, "deduped plan must have 2 total steps");
                assert_eq!(message, "Installing Fancy Alpha");
                saw_named_install = true;
            }
        }
        assert!(
            saw_named_install,
            "expected installing progress with cm.name"
        );
    }

    #[tokio::test]
    async fn apply_loadout_rejects_live_conflicts_under_lock_before_disabling() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
        let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
        let srv = start_server(vec![
            ("/a.zip".into(), a_zip.clone()),
            ("/b.zip".into(), b_zip.clone()),
            ("/extra.zip".into(), extra_zip.clone()),
        ])
        .await;
        let url = |p: &str| format!("http://{}{p}", srv.addr);

        let base_a = make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/a.zip"),
            &a_zip,
            vec![],
        );
        let base_b = make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/b.zip"),
            &b_zip,
            vec![],
        );
        let base_extra = make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/extra.zip"),
            &extra_zip,
            vec![],
        );
        let cat_clean =
            make_loadout_catalog(vec![base_a.clone(), base_b.clone(), base_extra.clone()]);

        h.engine
            .install_mod(&cat_clean, GAME_ID, "extra", CancellationToken::new())
            .await
            .expect("install extra");

        // Case 1: stale plan had no internal_conflicts, live catalog now marks a <-> b conflicting.
        let plan_ab = plan_loadout(
            &LoadoutCode {
                game_id: GAME_ID.into(),
                mod_ids: vec!["a".into(), "b".into()],
            },
            &cat_clean,
            &h.state_store.load().await.unwrap(),
            false,
        );
        assert!(plan_ab.internal_conflicts.is_empty());
        assert_eq!(plan_ab.disable.len(), 1);

        let mut conflict_a = base_a.clone();
        conflict_a.conflicts = vec!["b".into()];
        let mut conflict_b = base_b.clone();
        conflict_b.conflicts = vec!["a".into()];
        let cat_internal = make_loadout_catalog(vec![conflict_a, conflict_b, base_extra.clone()]);

        let err = h
            .engine
            .apply_loadout(&cat_internal, &plan_ab, CancellationToken::new())
            .await
            .expect_err("live internal conflict must fail under lock");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");
        // Phase (a) must not have disabled `extra`.
        assert!(
            h.state_store.load().await.unwrap().games[GAME_ID].mods["extra"].enabled,
            "extra must remain enabled when lock-time internal conflict fails"
        );

        // Case 2: stale plan (keep_extra_mods: true) missed an extra enabled after planning that conflicts with `a`.
        let mut a_conflicts_extra = base_a;
        a_conflicts_extra.conflicts = vec!["extra".into()];
        let mut extra_conflicts_a = base_extra;
        extra_conflicts_a.conflicts = vec!["a".into()];
        let cat_extra_conflict =
            make_loadout_catalog(vec![a_conflicts_extra, base_b, extra_conflicts_a]);

        h.engine
            .disable_mod(GAME_ID, "extra", false, CancellationToken::new())
            .await
            .expect("disable extra before planning");
        let stale_plan = plan_loadout(
            &LoadoutCode {
                game_id: GAME_ID.into(),
                mod_ids: vec!["a".into()],
            },
            &cat_extra_conflict,
            &h.state_store.load().await.unwrap(),
            true,
        );
        assert!(stale_plan.disable.is_empty());

        // Re-enable `extra` after planning, before apply_loadout runs.
        h.engine
            .enable_mod(
                Some(&cat_extra_conflict),
                GAME_ID,
                "extra",
                false,
                CancellationToken::new(),
            )
            .await
            .expect("re-enable extra");
        let err = h
            .engine
            .apply_loadout(&cat_extra_conflict, &stale_plan, CancellationToken::new())
            .await
            .expect_err("newly-enabled conflicting extra must fail under lock");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");
        assert!(
            !h.state_store.load().await.unwrap().games[GAME_ID]
                .mods
                .contains_key("a")
        );
    }

    #[tokio::test]
    async fn apply_loadout_emits_done_progress_on_both_noop_early_returns() {
        use crate::loadout::{LoadoutCode, plan_loadout};

        let h = setup_harness().await;
        let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
        let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
        let cat = make_loadout_catalog(vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &a_zip,
            vec![],
        )]);

        let code = LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        };
        // Plan built before install (non-empty change_count == 1).
        let stale_install_plan =
            plan_loadout(&code, &cat, &h.state_store.load().await.unwrap(), false);
        assert_eq!(stale_install_plan.change_count(), 1);

        // Install `a` so both no-op branches can be exercised.
        h.engine
            .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("install a");

        // Early return 1: plan.change_count() == 0.
        let noop_plan = plan_loadout(&code, &cat, &h.state_store.load().await.unwrap(), false);
        assert_eq!(noop_plan.change_count(), 0);
        let mut rx1 = h.engine.subscribe_events();
        let res1 = h
            .engine
            .apply_loadout(&cat, &noop_plan, CancellationToken::new())
            .await
            .expect("noop apply");
        assert_eq!(res1, LoadoutApplyResult::default());
        let mut saw_done_1 = false;
        while let Ok(ev) = rx1.try_recv() {
            if matches!(ev, CoreEvent::LoadoutProgress { ref stage, step: 0, total: 0, .. } if stage == "done")
            {
                saw_done_1 = true;
            }
        }
        assert!(
            saw_done_1,
            "expected done LoadoutProgress on change_count == 0"
        );

        // Early return 2: stale non-empty plan where state already matches under lock.
        let mut rx2 = h.engine.subscribe_events();
        let res2 = h
            .engine
            .apply_loadout(&cat, &stale_install_plan, CancellationToken::new())
            .await
            .expect("stale noop apply");
        assert_eq!(res2, LoadoutApplyResult::default());
        let mut saw_done_2 = false;
        while let Ok(ev) = rx2.try_recv() {
            if matches!(ev, CoreEvent::LoadoutProgress { ref stage, step: 0, total: 0, .. } if stage == "done")
            {
                saw_done_2 = true;
            }
        }
        assert!(
            saw_done_2,
            "expected done LoadoutProgress on live-empty pending_targets"
        );
    }

    fn make_catalog(mods: Vec<Mod>) -> Catalog {
        Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods,
        }
    }

    async fn start_counting_server(
        routes: Vec<(String, Vec<u8>)>,
    ) -> (TestServer, Arc<std::sync::Mutex<HashMap<String, usize>>>) {
        let map: Arc<HashMap<String, Vec<u8>>> = Arc::new(routes.into_iter().collect());
        let hits: Arc<std::sync::Mutex<HashMap<String, usize>>> =
            Arc::new(std::sync::Mutex::new(HashMap::new()));
        let hits_bg = hits.clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let map = map.clone();
                let hits_bg = hits_bg.clone();
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let n = match sock.read(&mut req_buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    {
                        let mut counts = hits_bg.lock().unwrap_or_else(|e| e.into_inner());
                        *counts.entry(path.clone()).or_insert(0) += 1;
                    }
                    if let Some(body) = map.get(&path) {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    } else {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    }
                });
            }
        });
        (TestServer { addr, handle }, hits)
    }

    #[tokio::test]
    async fn update_enabled_mod_installs_new_missing_dep_and_reenables_disabled_dep() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
        let c_v1 = make_zip(&[("BepInEx/plugins/c.dll", b"c-v1")]);

        let srv = start_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/b1.zip".into(), b_v1.clone()),
            ("/c1.zip".into(), c_v1.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a1.zip", srv.addr),
                &a_v1,
                vec![],
            ),
            make_archive_mod(
                "c",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/c1.zip", srv.addr),
                &c_v1,
                vec![],
            ),
        ]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "c", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "c", false, CancellationToken::new())
            .await
            .unwrap();

        // Seed vanilla_snapshot to verify updating with new deps clears it.
        h.state_store
            .update(|st| {
                st.ensure_game(GAME_ID).vanilla_snapshot = vec!["c".into()];
                Ok(())
            })
            .await
            .unwrap();

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec!["b", "c"],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/b1.zip", srv.addr),
                &b_v1,
                vec![],
            ),
            make_archive_mod(
                "c",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/c1.zip", srv.addr),
                &c_v1,
                vec![],
            ),
        ]);

        h.engine
            .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("update a with new missing+disabled deps");

        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert_eq!(gs.mods["a"].version, "2.0.0");
        assert!(gs.mods["a"].enabled);
        assert!(gs.mods["b"].enabled);
        assert!(gs.mods["c"].enabled);
        assert!(gs.vanilla_snapshot.is_empty());
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/a.dll")).unwrap(),
            b"a-v2"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/b.dll")).unwrap(),
            b"b-v1"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/c.dll")).unwrap(),
            b"c-v1"
        );
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_enabled_mod_conflict_in_new_dep_rolls_back_atomically() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
        let x_v1 = make_zip(&[("BepInEx/plugins/x.dll", b"x-v1")]);

        let srv = start_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/b1.zip".into(), b_v1.clone()),
            ("/x1.zip".into(), x_v1.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a1.zip", srv.addr),
                &a_v1,
                vec![],
            ),
            make_archive_mod(
                "x",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/x1.zip", srv.addr),
                &x_v1,
                vec![],
            ),
        ]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "x", CancellationToken::new())
            .await
            .unwrap();

        let mut mod_b = make_archive_mod(
            "b",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b1.zip", srv.addr),
            &b_v1,
            vec![],
        );
        mod_b.conflicts = vec!["x".into()];
        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec!["b"],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            mod_b,
            make_archive_mod(
                "x",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/x1.zip", srv.addr),
                &x_v1,
                vec![],
            ),
        ]);

        let err = h
            .engine
            .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
            .await
            .expect_err("must reject conflicting new dep");
        assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert_eq!(gs.mods["a"].version, "1.0.0");
        assert!(!gs.mods.contains_key("b"));
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/a.dll")).unwrap(),
            b"a-v1"
        );
        assert!(!h.game_path.join("BepInEx/plugins/b.dll").exists());
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_enabled_mod_v2_dropping_v1_conflict_does_not_false_conflict() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let x_v1 = make_zip(&[("BepInEx/plugins/x.dll", b"x-v1")]);

        let srv = start_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/x1.zip".into(), x_v1.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a1.zip", srv.addr),
                &a_v1,
                vec![],
            ),
            make_archive_mod(
                "x",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/x1.zip", srv.addr),
                &x_v1,
                vec![],
            ),
        ]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "x", CancellationToken::new())
            .await
            .unwrap();

        // Simulate stale v1 metadata in state.json listing conflict with `x`.
        h.state_store
            .update(|st| {
                st.ensure_game(GAME_ID).mods.get_mut("a").unwrap().conflicts = vec!["x".into()];
                Ok(())
            })
            .await
            .unwrap();

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "x",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/x1.zip", srv.addr),
                &x_v1,
                vec![],
            ),
        ]);

        h.engine
            .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("v2 dropping v1 conflict must not false-conflict");
        let st = h.state_store.load().await.unwrap();
        assert_eq!(st.games[GAME_ID].mods["a"].version, "2.0.0");
        assert!(st.games[GAME_ID].mods["a"].conflicts.is_empty());
    }

    #[tokio::test]
    async fn update_enabled_mod_file_handoff_to_new_dep_preserves_file_without_false_backup() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[
            ("BepInEx/plugins/a.dll", b"a-v1"),
            ("BepInEx/plugins/shared.dll", b"shared-v1"),
        ]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let b_v1 = make_zip(&[("BepInEx/plugins/shared.dll", b"shared-v2")]);

        let srv = start_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/b1.zip".into(), b_v1.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        )]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec!["b"],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/b1.zip", srv.addr),
                &b_v1,
                vec![],
            ),
        ]);

        h.engine
            .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("handoff update succeeds");

        let shared_path = h.game_path.join("BepInEx/plugins/shared.dll");
        assert_eq!(fs::read(&shared_path).unwrap(), b"shared-v2");
        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        let shared_key = normalize_path_key("BepInEx/plugins/shared.dll");
        assert!(
            !gs.backups.contains_key(&shared_key),
            "must not record A v1 file as vanilla backup"
        );
        assert!(gs.mods["b"].files.iter().all(|f| !f.backed_up));
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_disabled_mod_gains_dep_without_auto_enabling() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);

        let srv = start_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/b1.zip".into(), b_v1.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        )]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "a", false, CancellationToken::new())
            .await
            .unwrap();

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec!["b"],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/b1.zip", srv.addr),
                &b_v1,
                vec![],
            ),
        ]);

        h.engine
            .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
            .await
            .expect("disabled mod update succeeds");

        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert!(!gs.mods["a"].enabled);
        assert_eq!(gs.mods["a"].version, "2.0.0");
        assert_eq!(gs.mods["a"].requires, vec!["b"]);
        assert!(!gs.mods.contains_key("b"));

        let err = h
            .engine
            .enable_mod(Some(&cat_v2), GAME_ID, "a", false, CancellationToken::new())
            .await
            .expect_err("enabling disabled mod with missing dep must fail");
        assert!(
            matches!(err, AppError::MissingDeps { ref not_installed, .. } if not_installed == &vec!["b".to_string()]),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn update_all_updates_queued_dep_before_dependent_without_duplicate_download() {
        let h = setup_harness().await;
        let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
        let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
        let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
        let b_v2 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v2")]);

        let (srv, hits) = start_counting_server(vec![
            ("/a1.zip".into(), a_v1.clone()),
            ("/a2.zip".into(), a_v2.clone()),
            ("/b1.zip".into(), b_v1.clone()),
            ("/b2.zip".into(), b_v2.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a1.zip", srv.addr),
                &a_v1,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("library"),
                vec![],
                format!("http://{}/b1.zip", srv.addr),
                &b_v1,
                vec![],
            ),
        ]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "b", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "b", false, CancellationToken::new())
            .await
            .unwrap();

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "a",
                "2.0.0",
                Some("plugin"),
                vec!["b"],
                format!("http://{}/a2.zip", srv.addr),
                &a_v2,
                vec![],
            ),
            make_archive_mod(
                "b",
                "2.0.0",
                Some("library"),
                vec![],
                format!("http://{}/b2.zip", srv.addr),
                &b_v2,
                vec![],
            ),
        ]);

        let res = h
            .engine
            .update_all(&cat_v2, GAME_ID, CancellationToken::new())
            .await
            .expect("update_all succeeds");
        assert!(!res.cancelled);
        assert_eq!(res.updated, vec!["b", "a"]);
        assert!(res.failed.is_empty());

        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert!(gs.mods["b"].enabled);
        assert_eq!(gs.mods["b"].version, "2.0.0");
        assert!(gs.mods["a"].enabled);
        assert_eq!(gs.mods["a"].version, "2.0.0");
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/b.dll")).unwrap(),
            b"b-v2"
        );
        let b2_hits = hits.lock().unwrap().get("/b2.zip").copied().unwrap_or(0);
        assert_eq!(b2_hits, 1, "dep B v2 must only be downloaded once");
    }

    #[tokio::test]
    async fn update_all_cancel_mid_batch_preserves_completed_and_stops() {
        let h = setup_harness().await;
        let m1_v1 = make_zip(&[("BepInEx/plugins/m1.dll", b"m1-v1")]);
        let m1_v2 = make_zip(&[("BepInEx/plugins/m1.dll", b"m1-v2")]);
        let m2_v1 = make_zip(&[("BepInEx/plugins/m2.dll", b"m2-v1")]);
        let m2_v2 = make_zip(&[("BepInEx/plugins/m2.dll", b"m2-v2")]);

        let srv = start_server(vec![
            ("/m1-1.zip".into(), m1_v1.clone()),
            ("/m1-2.zip".into(), m1_v2.clone()),
            ("/m2-1.zip".into(), m2_v1.clone()),
            ("/m2-2.zip".into(), m2_v2.clone()),
        ])
        .await;

        let cat_v1 = make_catalog(vec![
            make_archive_mod(
                "m1",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m1-1.zip", srv.addr),
                &m1_v1,
                vec![],
            ),
            make_archive_mod(
                "m2",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m2-1.zip", srv.addr),
                &m2_v1,
                vec![],
            ),
        ]);
        h.engine
            .install_mod(&cat_v1, GAME_ID, "m1", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .install_mod(&cat_v1, GAME_ID, "m2", CancellationToken::new())
            .await
            .unwrap();

        let token = CancellationToken::new();
        let cancel_tok = token.clone();
        // Cancel deterministically as soon as the server receives the request for m2's v2 archive.
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let cancel_addr = listener.local_addr().expect("local addr");
        let m1_v2_srv = m1_v2.clone();
        let cancel_srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let m1_v2_srv = m1_v2_srv.clone();
                let cancel_tok = cancel_tok.clone();
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let n = match sock.read(&mut req_buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if path == "/m1-2.zip" {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            m1_v2_srv.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(&m1_v2_srv).await;
                    } else if path == "/m2-2.zip" {
                        cancel_tok.cancel();
                        // Hold open briefly until client drops after cancellation.
                        let _ = tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                });
            }
        });

        let cat_v2 = make_catalog(vec![
            make_archive_mod(
                "m1",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{cancel_addr}/m1-2.zip"),
                &m1_v2,
                vec![],
            ),
            make_archive_mod(
                "m2",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{cancel_addr}/m2-2.zip"),
                &m2_v2,
                vec![],
            ),
        ]);

        let res = h
            .engine
            .update_all(&cat_v2, GAME_ID, token)
            .await
            .expect("cancelled update_all returns Ok with cancelled=true");
        cancel_srv.abort();

        assert!(res.cancelled);
        assert_eq!(res.updated, vec!["m1"]);
        assert!(res.failed.is_empty());

        let st = h.state_store.load().await.unwrap();
        let gs = &st.games[GAME_ID];
        assert_eq!(gs.mods["m1"].version, "2.0.0");
        assert_eq!(gs.mods["m2"].version, "1.0.0");
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/m1.dll")).unwrap(),
            b"m1-v2"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/m2.dll")).unwrap(),
            b"m2-v1"
        );
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn enable_and_restore_vanilla_fail_pre_mutation_when_preserved_config_missing() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("BepInEx/plugins/alpha.dll", b"alpha-v1"),
            ("BepInEx/config/alpha.cfg", b"stock-cfg"),
        ]);
        let srv = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = make_catalog(vec![make_archive_mod(
            "alpha",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/alpha.zip", srv.addr),
            &zip,
            vec!["BepInEx/config/*.cfg"],
        )]);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .unwrap();
        let cfg_path = h.game_path.join("BepInEx/config/alpha.cfg");
        fs::write(&cfg_path, b"user-edited").unwrap();

        h.engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .unwrap();
        fs::remove_file(&cfg_path).unwrap();

        let err = h
            .engine
            .enable_mod(None, GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect_err("enable must fail pre-mutation when preserved config missing");
        match err {
            AppError::NotFound { resource, message } => {
                assert_eq!(resource, "payload");
                assert!(
                    message.contains("Repair"),
                    "error should direct user to Repair, got: {message}"
                );
                assert!(
                    message.contains("alpha.cfg"),
                    "error should name missing preserved config, got: {message}"
                );
            }
            other => panic!("expected AppError::NotFound(payload), got {other:?}"),
        }

        // Verify zero disk/state mutation.
        assert!(!h.game_path.join("BepInEx/plugins/alpha.dll").exists());
        assert!(!cfg_path.exists());
        let st = h.state_store.load().await.unwrap();
        let alpha = &st.games[GAME_ID].mods["alpha"];
        assert!(!alpha.enabled);
        assert!(
            alpha
                .files
                .iter()
                .find(|f| f.rel_path == "BepInEx/config/alpha.cfg")
                .unwrap()
                .preserved_on_disable
        );
        assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["alpha"]);
        assert_tmp_clean(&h.game_path);

        // restore_vanilla_snapshot also fails pre-mutation and preserves vanilla_snapshot.
        let err = h
            .engine
            .restore_vanilla_snapshot(None, GAME_ID, CancellationToken::new())
            .await
            .expect_err("restore_vanilla_snapshot must fail");
        match err {
            AppError::NotFound { resource, message } => {
                assert_eq!(resource, "payload");
                assert!(message.contains("Repair"), "got: {message}");
            }
            other => panic!("expected AppError::NotFound(payload), got {other:?}"),
        }
        let st_after = h.state_store.load().await.unwrap();
        assert_eq!(st_after.games[GAME_ID].vanilla_snapshot, vec!["alpha"]);
        assert!(!st_after.games[GAME_ID].mods["alpha"].enabled);
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_disabled_mod_clears_stale_preserved_on_disable_when_missing() {
        let h = setup_harness().await;
        let v1 = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p-v1"),
            ("BepInEx/config/deleted.cfg", b"v1-deleted"),
            ("BepInEx/config/intact.cfg", b"v1-intact"),
        ]);
        let v2 = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p-v2"),
            ("BepInEx/config/deleted.cfg", b"v2-deleted"),
            ("BepInEx/config/intact.cfg", b"v2-intact"),
        ]);
        let srv = start_server(vec![
            ("/v1.zip".into(), v1.clone()),
            ("/v2.zip".into(), v2.clone()),
        ])
        .await;
        let cat_v1 = make_catalog(vec![make_archive_mod(
            "p",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/v1.zip", srv.addr),
            &v1,
            vec!["BepInEx/config/*.cfg"],
        )]);
        let cat_v2 = make_catalog(vec![make_archive_mod(
            "p",
            "2.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/v2.zip", srv.addr),
            &v2,
            vec!["BepInEx/config/*.cfg"],
        )]);

        h.engine
            .install_mod(&cat_v1, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        let deleted_cfg = h.game_path.join("BepInEx/config/deleted.cfg");
        let intact_cfg = h.game_path.join("BepInEx/config/intact.cfg");
        fs::write(&deleted_cfg, b"user-deleted").unwrap();
        fs::write(&intact_cfg, b"user-intact").unwrap();

        h.engine
            .disable_mod(GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        fs::remove_file(&deleted_cfg).unwrap();

        h.engine
            .update_mod(&cat_v2, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();

        let st = h.state_store.load().await.unwrap();
        let p = &st.games[GAME_ID].mods["p"];
        assert!(!p.enabled);
        assert_eq!(p.version, "2.0.0");
        assert!(
            !p.files
                .iter()
                .find(|f| f.rel_path == "BepInEx/config/deleted.cfg")
                .unwrap()
                .preserved_on_disable
        );
        assert!(
            p.files
                .iter()
                .find(|f| f.rel_path == "BepInEx/config/intact.cfg")
                .unwrap()
                .preserved_on_disable
        );

        let gs = h.engine.reconcile_game(GAME_ID).await.unwrap();
        assert_eq!(gs.mods["p"].status, ModStatus::Ok);

        h.engine
            .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/p.dll")).unwrap(),
            b"p-v2"
        );
        assert_eq!(fs::read(&deleted_cfg).unwrap(), b"v2-deleted");
        assert_eq!(fs::read(&intact_cfg).unwrap(), b"user-intact");
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn uninstall_disabled_mod_with_missing_preserved_config_succeeds() {
        for remove_modified_configs in [false, true] {
            let h = setup_harness().await;
            let zip = make_zip(&[
                ("BepInEx/plugins/p.dll", b"p-v1"),
                ("BepInEx/config/p.cfg", b"stock-cfg"),
            ]);
            let srv = start_server(vec![("/p.zip".into(), zip.clone())]).await;
            let cat = make_catalog(vec![make_archive_mod(
                "p",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/p.zip", srv.addr),
                &zip,
                vec!["BepInEx/config/*.cfg"],
            )]);

            h.engine
                .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
                .await
                .unwrap();
            let cfg_path = h.game_path.join("BepInEx/config/p.cfg");
            fs::write(&cfg_path, b"user-cfg").unwrap();
            h.engine
                .disable_mod(GAME_ID, "p", false, CancellationToken::new())
                .await
                .unwrap();
            fs::remove_file(&cfg_path).unwrap();

            h.engine
                .uninstall_mod(
                    GAME_ID,
                    "p",
                    false,
                    remove_modified_configs,
                    CancellationToken::new(),
                )
                .await
                .expect("uninstall disabled mod with missing preserved config must succeed");

            let st = h.state_store.load().await.unwrap();
            assert!(!st.games[GAME_ID].mods.contains_key("p"));
            assert!(!disabled_mod_dir(&h.game_path, "p").exists());
            assert_tmp_clean(&h.game_path);
        }
    }

    #[tokio::test]
    async fn stage_mod_for_enable_redownloads_disabled_dep_with_missing_preserved_config() {
        let h = setup_harness().await;
        let dep_zip = make_zip(&[
            ("BepInEx/plugins/dep.dll", b"dep-v1"),
            ("BepInEx/config/deleted.cfg", b"stock-deleted"),
            ("BepInEx/config/intact.cfg", b"stock-intact"),
        ]);
        let child_zip = make_zip(&[("BepInEx/plugins/child.dll", b"child-v1")]);
        let srv = start_server(vec![
            ("/dep.zip".into(), dep_zip.clone()),
            ("/child.zip".into(), child_zip.clone()),
        ])
        .await;
        let cat = make_catalog(vec![
            make_archive_mod(
                "dep",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/dep.zip", srv.addr),
                &dep_zip,
                vec!["BepInEx/config/*.cfg"],
            ),
            make_archive_mod(
                "child",
                "1.0.0",
                Some("plugin"),
                vec!["dep"],
                format!("http://{}/child.zip", srv.addr),
                &child_zip,
                vec![],
            ),
        ]);

        h.engine
            .install_mod(&cat, GAME_ID, "dep", CancellationToken::new())
            .await
            .unwrap();
        let deleted_cfg = h.game_path.join("BepInEx/config/deleted.cfg");
        let intact_cfg = h.game_path.join("BepInEx/config/intact.cfg");
        fs::write(&deleted_cfg, b"user-deleted").unwrap();
        fs::write(&intact_cfg, b"user-intact").unwrap();

        h.engine
            .disable_mod(GAME_ID, "dep", false, CancellationToken::new())
            .await
            .unwrap();
        fs::remove_file(&deleted_cfg).unwrap();

        // Installing child requires dep; stage_mod_for_enable sees missing preserved config and falls back to re-download.
        h.engine
            .install_mod(&cat, GAME_ID, "child", CancellationToken::new())
            .await
            .expect("install child must recover disabled dep via re-download fallback");

        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/dep.dll")).unwrap(),
            b"dep-v1"
        );
        assert_eq!(
            fs::read(h.game_path.join("BepInEx/plugins/child.dll")).unwrap(),
            b"child-v1"
        );
        assert_eq!(fs::read(&deleted_cfg).unwrap(), b"stock-deleted");
        assert_eq!(
            fs::read(&intact_cfg).unwrap(),
            b"user-intact",
            "re-download fallback must preserve intact sibling preserved config"
        );
        assert!(
            !disabled_mod_dir(&h.game_path, "dep").exists(),
            "stale disabled payload dir should be cleaned after re-download enable"
        );
        let st = h.state_store.load().await.unwrap();
        assert!(st.games[GAME_ID].mods["dep"].enabled);
        assert!(
            st.games[GAME_ID].mods["dep"]
                .files
                .iter()
                .all(|f| !f.preserved_on_disable)
        );
        assert!(st.games[GAME_ID].backups.is_empty());
        assert_tmp_clean(&h.game_path);
    }
}
