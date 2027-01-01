//! Direct-install deployment engine with transactional rollback.

mod fs_ops;
mod graph;
mod install;
mod loadout_apply;
mod manage;
#[cfg(test)]
mod tests;
mod update;

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex as StdMutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedMutexGuard, OwnedRwLockReadGuard, broadcast};
use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    catalog::{CatalogSource, Game, Mod, ModInstall},
    config::{Config, ConfigStore},
    download::{DownloadProgress, Downloader},
    error::{AppError, Result, map_io_error},
    extract::{self, ExtractLimits, ExtractOptions, StagedFile},
    platform::{RunningProcess, find_running_game_process_os},
    state::{GameState, StateStore},
    steam::{SteamDetector, verify_folder_sync},
    updater::AppUpdateStatus,
};

pub(crate) use fs_ops::{ActiveOpGuard, join_rel_path, validate_mod_id_segment};
pub use fs_ops::{backups_dir, disabled_mod_dir, disabled_root, rainstaller_dir};
pub(crate) use graph::find_catalog_mod;

use fs_ops::{hash_file_sync, rename_same_volume_sync};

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

type RunningProcessProbe =
    Arc<dyn Fn(&Path, &CancellationToken) -> Result<Option<RunningProcess>> + Send + Sync>;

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
    running_process_probe: RunningProcessProbe,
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
            running_process_probe: Arc::new(find_running_game_process_os),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_running_process_probe(
        mut self,
        probe: impl Fn(&Path, &CancellationToken) -> Result<Option<RunningProcess>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.running_process_probe = Arc::new(probe);
        self
    }

    pub(crate) async fn ensure_game_not_running(
        &self,
        game_dir: &Path,
        game_id: &str,
        token: &CancellationToken,
    ) -> Result<()> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let probe = self.running_process_probe.clone();
        let dir = game_dir.to_path_buf();
        let gid = game_id.to_string();
        let tok = token.clone();
        if let Some(proc_info) = tokio::task::spawn_blocking(move || (probe)(&dir, &tok)).await?? {
            return Err(AppError::GameRunning {
                game_id: gid,
                executable: proc_info.executable,
                pid: proc_info.pid,
            });
        }
        Ok(())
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
