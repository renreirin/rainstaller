pub mod catalog;
pub mod config;
pub mod deploy;
pub mod download;
pub mod error;
pub mod extract;
pub mod loadout;
pub mod platform;
pub mod reconcile;
pub mod state;
pub mod steam;
pub mod updater;
pub mod updater_state;

pub use catalog::{
    Catalog, CatalogMeta, CatalogSource, FetchResult, Game, GameDetect, Mod, ModDownload,
    ModInstall,
};
pub use config::{
    APP_VERSION, Backdrop, Config, ConfigPatch, ConfigStore, DEFAULT_CATALOG_URL,
    GameLaunchOptions, LaunchMode, ModSort, ModSortDir, PhysicalRect, SIDEBAR_WIDTH_DEFAULT,
    SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN, Theme, USER_AGENT, WindowBounds, WorkArea,
    validate_physical_rect, validate_window_bounds,
};
pub use deploy::{CoreEvent, DeployEngine, InstallResult, LoadoutApplyResult, UpdateAllResult};
pub use download::{DownloadProgress, Downloader};
pub use error::{AppError, Result};
pub use loadout::{
    ExportLoadoutResult, LOADOUT_PREFIX, LoadoutCode, LoadoutConflictPair, LoadoutDisableItem,
    LoadoutDisableReason, LoadoutPlan, LoadoutUnsupportedItem, LoadoutUpdateItem,
    MAX_DECOMPRESSED_BYTES, decode_loadout, encode_loadout, export_game_loadout,
    looks_like_loadout_code, plan_loadout,
};
pub use platform::{
    LaunchOutcome, OpenConfigOutcome, RunningProcess, find_running_process_in_dir,
    is_safe_config_extension, parse_launch_args, resolve_contained_file_sync,
    resolve_game_config_dir_sync, static_dir_prefix_from_glob,
};
pub use reconcile::VerifyResult;
pub use state::{
    BackupEntry, DeployedFile, GameState, InstalledMod, ModStatus, STATE_SCHEMA_VERSION, State,
    StateStore,
};
pub use steam::{DetectResult, DetectSource, SteamDetector};
pub use updater::{
    AppUpdateStatus, RELEASE_API_URL, UpdateInfo, Updater, auto_update_enabled_for_build,
    is_auto_check_due, stage_verified_copy,
};
pub use updater_state::{AppliedUpdate, PendingUpdate, UpdaterCacheState, UpdaterStore};

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::{RwLock, broadcast};
use tokio_util::sync::CancellationToken;

use crate::catalog::CatalogClient;

const EVENTS_CHANNEL_CAPACITY: usize = 128;

/// High-level async facade over `rainstaller-core` subsystems.
#[derive(Clone)]
pub struct CoreEngine {
    cfg_store: ConfigStore,
    state_store: StateStore,
    cat_client: CatalogClient,
    steam_det: SteamDetector,
    updater: Updater,
    updater_store: UpdaterStore,
    deploy: DeployEngine,
    current_catalog: Arc<RwLock<Option<Catalog>>>,
    events_tx: broadcast::Sender<CoreEvent>,
}

/// Returns `%LOCALAPPDATA%\Rainstaller` (or platform local data dir equivalent).
pub fn local_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Rainstaller"))
}

impl CoreEngine {
    fn build(
        cfg_store: ConfigStore,
        steam_det: SteamDetector,
        cat_client: CatalogClient,
        downloader: Downloader,
        updater: Updater,
        updater_store: UpdaterStore,
    ) -> Self {
        let state_store = StateStore::new(cfg_store.state_path());
        let (events_tx, _rx) = broadcast::channel(EVENTS_CHANNEL_CAPACITY);
        let deploy = DeployEngine::new(
            cfg_store.clone(),
            state_store.clone(),
            downloader,
            steam_det.clone(),
            events_tx.clone(),
        );
        Self {
            cfg_store,
            state_store,
            cat_client,
            steam_det,
            updater,
            updater_store,
            deploy,
            current_catalog: Arc::new(RwLock::new(None)),
            events_tx,
        }
    }

    pub fn new_default() -> Result<Self> {
        let cfg_store = ConfigStore::default_store()?;
        let cat_client = CatalogClient::new(cfg_store.catalog_cache_path(), USER_AGENT)?;
        let downloader = Downloader::new(USER_AGENT)?;
        let updater = Updater::new(downloader.clone(), None, None, Some(USER_AGENT))?;
        let updates_dir = local_data_dir()
            .map(|d| d.join("updates"))
            .unwrap_or_else(|| cfg_store.base_dir().join("updates"));
        let updater_store = UpdaterStore::new(updates_dir);
        let steam_det = SteamDetector::default_detector();
        Ok(Self::build(
            cfg_store,
            steam_det,
            cat_client,
            downloader,
            updater,
            updater_store,
        ))
    }

    pub fn with_base_dir(base_dir: PathBuf) -> Result<Self> {
        let cfg_store = ConfigStore::new(base_dir);
        let cat_client = CatalogClient::new(cfg_store.catalog_cache_path(), USER_AGENT)?;
        let downloader = Downloader::new(USER_AGENT)?;
        let updater = Updater::new(downloader.clone(), None, None, Some(USER_AGENT))?;
        let updater_store = UpdaterStore::new(cfg_store.base_dir().join("updates"));
        let steam_det = SteamDetector::default_detector();
        Ok(Self::build(
            cfg_store,
            steam_det,
            cat_client,
            downloader,
            updater,
            updater_store,
        ))
    }

    #[cfg(test)]
    pub fn with_test_deps(
        base_dir: PathBuf,
        steam_det: SteamDetector,
        cat_client: CatalogClient,
        downloader: Downloader,
    ) -> Self {
        let cfg_store = ConfigStore::new(base_dir);
        let updater =
            Updater::new(downloader.clone(), None, None, Some(USER_AGENT)).expect("updater");
        let updater_store = UpdaterStore::new(cfg_store.base_dir().join("updates"));
        Self::build(
            cfg_store,
            steam_det,
            cat_client,
            downloader,
            updater,
            updater_store,
        )
    }

    #[cfg(test)]
    pub fn with_test_updater(base_dir: PathBuf, updater: Updater, downloader: Downloader) -> Self {
        let cfg_store = ConfigStore::new(base_dir);
        let cat_client =
            CatalogClient::new(cfg_store.catalog_cache_path(), USER_AGENT).expect("cat client");
        let updater_store = UpdaterStore::new(cfg_store.base_dir().join("updates"));
        let steam_det = SteamDetector::default_detector();
        Self::build(
            cfg_store,
            steam_det,
            cat_client,
            downloader,
            updater,
            updater_store,
        )
    }

    pub fn updater_store(&self) -> &UpdaterStore {
        &self.updater_store
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<CoreEvent> {
        self.events_tx.subscribe()
    }

    async fn get_catalog(&self) -> Result<Catalog> {
        if let Some(cat) = self.current_catalog.read().await.clone() {
            return Ok(cat);
        }
        let cached = self.cat_client.load_cache().await?;
        let Some((cat, _etag)) = cached else {
            return Err(AppError::NotFound {
                resource: "catalog".into(),
                message: "Catalog is not loaded".into(),
            });
        };
        let mut slot = self.current_catalog.write().await;
        if let Some(existing) = slot.clone() {
            return Ok(existing);
        }
        *slot = Some(cat.clone());
        Ok(cat)
    }

    async fn find_game(&self, game_id: &str) -> Result<Game> {
        let cat = self.get_catalog().await?;
        cat.games
            .into_iter()
            .find(|g| g.id == game_id)
            .ok_or_else(|| AppError::NotFound {
                resource: "game".into(),
                message: format!("Game {game_id:?} not found in catalog"),
            })
    }

    pub async fn fetch_catalog(
        &self,
        force: bool,
        token: CancellationToken,
    ) -> Result<FetchResult> {
        let cfg = self.cfg_store.load().await?;
        let res = self
            .cat_client
            .fetch(&cfg.catalog_url, force, &token)
            .await?;
        {
            let mut slot = self.current_catalog.write().await;
            *slot = res.catalog.clone();
        }
        let _ = self
            .events_tx
            .send(CoreEvent::CatalogSource { source: res.source });
        Ok(res)
    }

    pub async fn get_catalog_meta(&self) -> Result<CatalogMeta> {
        self.cat_client.meta().await
    }

    pub async fn detect_game_folder(&self, game_id: &str) -> Result<DetectResult> {
        let game = self.find_game(game_id).await?;
        self.steam_det.detect_game(&game.detect).await
    }

    pub async fn set_game_folder(&self, game_id: &str, path: PathBuf) -> Result<Vec<String>> {
        self.deploy.set_game_folder(game_id, path).await
    }

    pub async fn reset_game_folder(&self, game_id: &str) -> Result<Vec<String>> {
        self.deploy.reset_game_folder(game_id).await
    }

    pub async fn verify_game_folder(&self, game_id: &str) -> Result<bool> {
        let game = self.find_game(game_id).await?;
        let cfg = self.cfg_store.load().await?;
        let folder = cfg
            .game_folders
            .get(game_id)
            .filter(|p| !p.as_os_str().is_empty())
            .cloned();
        let folder = match folder {
            Some(p) => Some(p),
            None => {
                let st = self.state_store.load().await?;
                st.games
                    .get(game_id)
                    .and_then(|gs| gs.deployed_root.clone())
                    .filter(|p| !p.as_os_str().is_empty())
            }
        };
        let Some(folder) = folder else {
            return Ok(false);
        };
        self.steam_det
            .verify_folder(&folder, &game.detect.executable)
            .await
    }

    pub async fn open_folder(&self, path: PathBuf) -> Result<()> {
        platform::open_folder(path).await
    }

    pub async fn resolve_game_config_dir(
        &self,
        game_id: &str,
        game_dir: PathBuf,
        game_state: Option<GameState>,
    ) -> Option<PathBuf> {
        let deployed_preserved: Vec<String> = game_state
            .into_iter()
            .flat_map(|gs| gs.mods.into_values())
            .flat_map(|m| {
                let enabled = m.enabled;
                m.files
                    .into_iter()
                    .filter(move |f| f.preserve && (enabled || f.preserved_on_disable))
                    .map(|f| f.rel_path)
            })
            .collect();
        let catalog_globs: Vec<String> = self
            .current_catalog
            .read()
            .await
            .as_ref()
            .map(|cat| {
                cat.mods
                    .iter()
                    .filter(|m| m.game_id == game_id)
                    .flat_map(|m| m.install.preserve_paths.iter().cloned())
                    .collect()
            })
            .unwrap_or_default();
        tokio::task::spawn_blocking(move || {
            let deployed_refs: Vec<&str> = deployed_preserved.iter().map(String::as_str).collect();
            let glob_refs: Vec<&str> = catalog_globs.iter().map(String::as_str).collect();
            platform::resolve_game_config_dir_sync(&game_dir, &deployed_refs, &glob_refs)
        })
        .await
        .ok()
        .flatten()
    }

    pub async fn reveal_in_explorer(&self, game_dir: PathBuf, rel_path: String) -> Result<()> {
        platform::reveal_in_explorer(game_dir, rel_path).await
    }

    pub async fn open_config_file(
        &self,
        game_dir: PathBuf,
        rel_path: String,
    ) -> Result<OpenConfigOutcome> {
        platform::open_config_file(game_dir, rel_path).await
    }

    async fn resolve_game_dir_for_launch(
        &self,
        game_id: &str,
        game: &Game,
        cfg: &Config,
    ) -> Result<PathBuf> {
        if let Some(override_dir) = cfg
            .game_folders
            .get(game_id)
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Ok(override_dir.clone());
        }
        if let Some(detected) = self
            .steam_det
            .detect_game(&game.detect)
            .await
            .ok()
            .and_then(|d| d.path)
            .filter(|p| !p.as_os_str().is_empty())
        {
            return Ok(detected);
        }
        let st = self.state_store.load().await?;
        st.games
            .get(game_id)
            .and_then(|gs| gs.deployed_root.clone())
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| AppError::GameExeMissing {
                game_id: game.id.clone(),
                path: PathBuf::new(),
                executable: game.detect.executable.clone(),
            })
    }

    /// Reports whether the active folder for `game_id` is an ACF-backed Steam library install.
    pub async fn is_game_steam_managed(&self, game_id: &str) -> bool {
        let Ok(game) = self.find_game(game_id).await else {
            return false;
        };
        let Ok(cfg) = self.cfg_store.load().await else {
            return false;
        };
        let Ok(game_dir) = self
            .resolve_game_dir_for_launch(game_id, &game, &cfg)
            .await
        else {
            return false;
        };
        self.steam_det
            .is_steam_managed_install(&game_dir, &game)
            .await
    }

    pub async fn launch_game(&self, game_id: &str) -> Result<LaunchOutcome> {
        self.launch_game_with(game_id, platform::spawn_game_exe_os, platform::open_url_os)
            .await
    }

    pub(crate) async fn launch_game_with<S, O>(
        &self,
        game_id: &str,
        spawn_exe: S,
        open_url: O,
    ) -> Result<LaunchOutcome>
    where
        S: FnMut(&Path, &Path, &[String]) -> Result<()> + Send + 'static,
        O: FnMut(&str) -> Result<()> + Send + 'static,
    {
        let _op_rw = self.deploy.try_acquire_op()?;
        let _game_guard = self.deploy.try_game_lock(game_id).await?;

        let game = self.find_game(game_id).await?;
        let cfg = self.cfg_store.load().await?;
        let game_dir = self
            .resolve_game_dir_for_launch(game_id, &game, &cfg)
            .await?;

        let launch_options = cfg
            .game_launch_options
            .get(game_id)
            .cloned()
            .unwrap_or_default();
        let is_steam_managed = if launch_options.mode == LaunchMode::Auto
            && game.detect.steam_app_id.is_some_and(|id| id > 0)
        {
            self.steam_det
                .is_steam_managed_install(&game_dir, &game)
                .await
        } else {
            false
        };

        let steam_app_id = game.detect.steam_app_id.map(|id| id.to_string());
        let gid = game.id;
        let exe = game.detect.executable;
        tokio::task::spawn_blocking(move || {
            platform::launch_game_sync_with(
                &gid,
                &game_dir,
                &exe,
                steam_app_id.as_deref(),
                &launch_options,
                is_steam_managed,
                spawn_exe,
                open_url,
            )
        })
        .await?
    }

    pub async fn get_game_state(&self, game_id: &str) -> Result<GameState> {
        self.deploy.reconcile_game(game_id).await
    }

    pub async fn export_loadout(&self, game_id: &str) -> Result<ExportLoadoutResult> {
        let cat = self.get_catalog().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        export_game_loadout(&cat, &gs, game_id)
    }

    pub async fn apply_loadout(
        &self,
        plan: &LoadoutPlan,
        token: CancellationToken,
    ) -> Result<LoadoutApplyResult> {
        let cat = self.get_catalog().await?;
        self.deploy.apply_loadout(&cat, plan, token).await
    }

    pub async fn install_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<InstallResult> {
        let cat = self.get_catalog().await?;
        self.deploy.install_mod(&cat, game_id, mod_id, token).await
    }

    pub fn cancel_operation(&self, mod_id: &str) -> bool {
        self.deploy.cancel_operation(mod_id)
    }

    pub async fn enable_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        let cat = self.get_catalog().await.ok();
        self.deploy
            .enable_mod(cat.as_ref(), game_id, mod_id, cascade, token)
            .await
    }

    pub async fn disable_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        self.deploy
            .disable_mod(game_id, mod_id, cascade, token)
            .await
    }

    pub async fn disable_all_mods(&self, game_id: &str) -> Result<Vec<String>> {
        self.deploy
            .disable_all_mods(game_id, CancellationToken::new())
            .await
    }

    pub async fn restore_vanilla_snapshot(&self, game_id: &str) -> Result<Vec<String>> {
        let cat = self.get_catalog().await.ok();
        self.deploy
            .restore_vanilla_snapshot(cat.as_ref(), game_id, CancellationToken::new())
            .await
    }

    pub async fn update_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<()> {
        let cat = self.get_catalog().await?;
        self.deploy.update_mod(&cat, game_id, mod_id, token).await
    }

    pub async fn update_all(
        &self,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<UpdateAllResult> {
        let cat = self.get_catalog().await?;
        self.deploy.update_all(&cat, game_id, token).await
    }

    pub async fn uninstall_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        remove_modified_configs: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        self.deploy
            .uninstall_mod(game_id, mod_id, cascade, remove_modified_configs, token)
            .await
    }

    pub async fn verify_mod_integrity(
        &self,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<VerifyResult> {
        self.deploy
            .verify_mod_integrity(game_id, mod_id, token)
            .await
    }

    pub async fn repair_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<()> {
        let cat = self.get_catalog().await.ok();
        self.deploy
            .repair_mod(cat.as_ref(), game_id, mod_id, token)
            .await
    }

    pub async fn get_settings(&self) -> Result<Config> {
        self.cfg_store.load().await
    }

    pub async fn update_settings(&self, patch: ConfigPatch) -> Result<Config> {
        if patch.game_folders.as_ref().is_some_and(|m| !m.is_empty()) {
            return Err(AppError::Validation {
                message: "Use set_game_folder or reset_game_folder to change game folders".into(),
                details: None,
            });
        }
        self.cfg_store.update(patch).await
    }

    fn emit_update_status(&self, status: &AppUpdateStatus) {
        let _ = self
            .events_tx
            .send(CoreEvent::AppUpdateStatus(status.clone()));
    }

    async fn verify_or_purge_pending(
        &self,
        pending: Option<PendingUpdate>,
        token: Option<&CancellationToken>,
    ) -> Result<Option<PendingUpdate>> {
        let Some(pending) = pending else {
            return Ok(None);
        };
        let exe_path = self.updater_store.pending_exe_path(&pending);
        let is_newer = updater::is_newer_version(self.updater.current_version(), &pending.version)
            .unwrap_or(false);
        if !is_newer {
            let remove_path = exe_path.clone();
            let _ = tokio::task::spawn_blocking(move || fs::remove_file(remove_path)).await;
            let stale_pending = pending.clone();
            let _ = self
                .updater_store
                .update_async(move |state| {
                    if state.pending.as_ref() == Some(&stale_pending) {
                        state.pending = None;
                    }
                })
                .await;
            self.updater_store.cleanup_old_cached_exes_async(None).await;
            return Ok(None);
        }

        let verify_path = exe_path.clone();
        let expected_sha = pending.sha256.clone();
        let verify_token = token.cloned();
        let verified = tokio::task::spawn_blocking(move || {
            updater::verify_file_sha256(&verify_path, &expected_sha, verify_token.as_ref())
        })
        .await?;

        match verified {
            Ok(true) => Ok(Some(pending)),
            Err(AppError::Cancelled) => Err(AppError::Cancelled),
            Ok(false) | Err(_) => {
                let remove_path = exe_path;
                let _ = tokio::task::spawn_blocking(move || fs::remove_file(remove_path)).await;
                let corrupt_pending = pending.clone();
                let _ = self
                    .updater_store
                    .update_async(move |state| {
                        if state.pending.as_ref() == Some(&corrupt_pending) {
                            state.pending = None;
                        }
                    })
                    .await;
                Ok(None)
            }
        }
    }

    pub async fn restore_pending_update(&self) -> AppUpdateStatus {
        let state = self.updater_store.load_async().await;
        if state.pending.is_none() {
            self.updater_store.cleanup_old_cached_exes_async(None).await;
            return AppUpdateStatus::Idle;
        }
        let status = match self.verify_or_purge_pending(state.pending, None).await {
            Ok(Some(pending)) => AppUpdateStatus::Ready(pending),
            Ok(None) | Err(_) => AppUpdateStatus::Idle,
        };
        self.emit_update_status(&status);
        status
    }

    pub async fn check_for_update(
        &self,
        force: bool,
        token: CancellationToken,
    ) -> Result<AppUpdateStatus> {
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let current_version = self.updater.current_version();

        let state = self.updater_store.load_async().await;
        let verified_pending = self
            .verify_or_purge_pending(state.pending.clone(), Some(&token))
            .await?;

        if !force && !is_auto_check_due(state.last_check_unix, state.last_check_ok, now_unix) {
            let status = resolve_status_for_release(
                current_version,
                state.cached_release.as_ref(),
                verified_pending,
                state.last_check_unix,
            );
            self.emit_update_status(&status);
            return Ok(status);
        }

        if force {
            self.emit_update_status(&AppUpdateStatus::Checking);
        }

        let if_none_match = if state.cached_release.is_some() {
            state
                .etag
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        } else {
            None
        };

        let outcome = self.updater.check_with_etag(if_none_match, &token).await;
        match outcome {
            Ok(updater::CheckOutcome::NotModified) => {
                let cached_release = match self
                    .updater_store
                    .update_async(move |state| {
                        state.last_check_unix = Some(now_unix);
                        state.last_check_ok = true;
                        state.cached_release.clone()
                    })
                    .await
                {
                    Ok(cached) => cached,
                    Err(err) => {
                        if force {
                            if let Some(pending) = verified_pending {
                                self.emit_update_status(&AppUpdateStatus::Ready(pending));
                            } else {
                                self.emit_update_status(&AppUpdateStatus::Failed {
                                    message: err.to_string(),
                                    retryable_info: None,
                                });
                            }
                        }
                        return Err(err);
                    }
                };

                let status = resolve_status_for_release(
                    current_version,
                    cached_release.as_ref(),
                    verified_pending,
                    Some(now_unix),
                );
                self.emit_update_status(&status);
                Ok(status)
            }
            Ok(updater::CheckOutcome::Modified { info, etag }) => {
                let info_for_store = info.clone();
                if let Err(err) = self
                    .updater_store
                    .update_async(move |state| {
                        state.etag = etag;
                        state.cached_release = Some(info_for_store);
                        state.last_check_unix = Some(now_unix);
                        state.last_check_ok = true;
                    })
                    .await
                {
                    if force {
                        if let Some(pending) = verified_pending {
                            self.emit_update_status(&AppUpdateStatus::Ready(pending));
                        } else {
                            self.emit_update_status(&AppUpdateStatus::Failed {
                                message: err.to_string(),
                                retryable_info: None,
                            });
                        }
                    }
                    return Err(err);
                }

                let status = resolve_status_for_release(
                    current_version,
                    Some(&info),
                    verified_pending,
                    Some(now_unix),
                );
                self.emit_update_status(&status);
                Ok(status)
            }
            Err(AppError::Cancelled) => {
                if force {
                    let fallback = verified_pending
                        .map(AppUpdateStatus::Ready)
                        .unwrap_or(AppUpdateStatus::Idle);
                    self.emit_update_status(&fallback);
                }
                Err(AppError::Cancelled)
            }
            Err(err) => {
                let _ = self
                    .updater_store
                    .update_async(move |state| {
                        state.last_check_unix = Some(now_unix);
                        state.last_check_ok = false;
                    })
                    .await;
                if force {
                    if let Some(pending) = verified_pending {
                        self.emit_update_status(&AppUpdateStatus::Ready(pending));
                    } else {
                        self.emit_update_status(&AppUpdateStatus::Failed {
                            message: err.to_string(),
                            retryable_info: None,
                        });
                    }
                }
                Err(err)
            }
        }
    }

    pub async fn download_update(
        &self,
        info: UpdateInfo,
        cancel: CancellationToken,
    ) -> Result<PendingUpdate> {
        if cancel.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let sanitized_version = match updater::sanitize_version_for_filename(&info.latest_version) {
            Ok(v) => v,
            Err(err) => {
                self.emit_update_status(&AppUpdateStatus::Failed {
                    message: err.to_string(),
                    retryable_info: Some(info),
                });
                return Err(err);
            }
        };
        let exe_filename = format!("Rainstaller-{sanitized_version}.exe");
        let dest_path = self.updater_store.updates_dir().join(&exe_filename);

        self.emit_update_status(&AppUpdateStatus::Downloading {
            info: info.clone(),
            downloaded: 0,
            total: None,
        });

        let want_sha = match self.updater.fetch_sha256(&info.sha256_url, &cancel).await {
            Ok(sha) => sha,
            Err(AppError::Cancelled) => {
                self.emit_update_status(&AppUpdateStatus::Available(info));
                return Err(AppError::Cancelled);
            }
            Err(err) => {
                self.emit_update_status(&AppUpdateStatus::Failed {
                    message: err.to_string(),
                    retryable_info: Some(info),
                });
                return Err(err);
            }
        };

        let events_tx = self.events_tx.clone();
        let progress_info = info.clone();
        let throttle = Duration::from_millis(250);
        let mut last_emit = Instant::now();

        let download_res = self
            .updater
            .download_exe(&info.exe_url, &dest_path, &want_sha, &cancel, move |p| {
                let is_final = (p.percent - 100.0).abs() < f64::EPSILON
                    || (p.total_bytes > 0 && p.bytes_downloaded >= p.total_bytes);
                let now = Instant::now();
                if is_final || now.duration_since(last_emit) >= throttle {
                    last_emit = now;
                    let total = (p.total_bytes > 0).then_some(p.total_bytes);
                    let _ =
                        events_tx.send(CoreEvent::AppUpdateStatus(AppUpdateStatus::Downloading {
                            info: progress_info.clone(),
                            downloaded: p.bytes_downloaded,
                            total,
                        }));
                }
            })
            .await;

        let (size_bytes, _actual_sha) = match download_res {
            Ok(res) => res,
            Err(AppError::Cancelled) => {
                self.emit_update_status(&AppUpdateStatus::Available(info));
                return Err(AppError::Cancelled);
            }
            Err(err) => {
                self.emit_update_status(&AppUpdateStatus::Failed {
                    message: err.to_string(),
                    retryable_info: Some(info),
                });
                return Err(err);
            }
        };

        self.updater_store
            .cleanup_old_cached_exes_async(Some(&exe_filename))
            .await;

        let published_at = {
            let trimmed = info.published_at.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        let pending = PendingUpdate {
            version: info.latest_version.clone(),
            sha256: want_sha,
            size_bytes,
            exe_filename,
            notes: info.notes.clone(),
            published_at,
            release_url: info.release_url.clone(),
        };

        let pending_for_store = pending.clone();
        if let Err(err) = self
            .updater_store
            .update_async(move |state| {
                state.pending = Some(pending_for_store);
            })
            .await
        {
            self.emit_update_status(&AppUpdateStatus::Failed {
                message: err.to_string(),
                retryable_info: Some(info),
            });
            return Err(err);
        }

        self.emit_update_status(&AppUpdateStatus::Ready(pending.clone()));
        Ok(pending)
    }

    pub async fn install_pending_update(&self) -> Result<()> {
        let current_exe = tokio::task::spawn_blocking(std::env::current_exe).await??;
        self.install_pending_update_for_exe(&current_exe).await
    }

    pub(crate) async fn install_pending_update_for_exe(&self, current_exe: &Path) -> Result<()> {
        let state = self.updater_store.load_async().await;
        let Some(pending) = state.pending.clone() else {
            return Err(AppError::NotFound {
                resource: "pending_update".into(),
                message: "No pending update is ready to install".into(),
            });
        };

        let retryable_info = state
            .cached_release
            .as_ref()
            .filter(|cached| {
                updater::versions_equal(&cached.latest_version, &pending.version)
                    && !cached.exe_url.is_empty()
                    && !cached.sha256_url.is_empty()
            })
            .cloned();

        let cached_exe = self.updater_store.pending_exe_path(&pending);
        let verify_path = cached_exe.clone();
        let expected_sha = pending.sha256.clone();
        let verify_res = tokio::task::spawn_blocking(move || {
            updater::verify_cached_exe_strict(&verify_path, &expected_sha)
        })
        .await?;

        if let Err(err) = verify_res {
            let remove_path = cached_exe;
            let _ = tokio::task::spawn_blocking(move || fs::remove_file(remove_path)).await;
            let failed_pending = pending.clone();
            let _ = self
                .updater_store
                .update_async(move |state| {
                    if state.pending.as_ref() == Some(&failed_pending) {
                        state.pending = None;
                    }
                })
                .await;
            self.emit_update_status(&AppUpdateStatus::Failed {
                message: err.to_string(),
                retryable_info,
            });
            return Err(err);
        }

        self.emit_update_status(&AppUpdateStatus::Installing);

        let install_res: Result<()> = async {
            let clean_target = updater::validate_target_exe_path(current_exe)?;
            let target_dir = clean_target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .ok_or_else(|| AppError::Validation {
                    message: "Invalid current executable path".into(),
                    details: None,
                })?
                .to_path_buf();

            let stage_dir =
                tokio::task::spawn_blocking(move || updater::create_stage_dir(&target_dir))
                    .await??;
            let mut stage_guard = updater::UpdateStageGuard::new(stage_dir.clone());
            let staged_exe = stage_dir.join(updater::EXE_ASSET_NAME);

            let copy_src = cached_exe;
            let copy_dst = staged_exe.clone();
            let copy_sha = pending.sha256.clone();
            tokio::task::spawn_blocking(move || {
                updater::stage_verified_copy(&copy_src, &copy_dst, &copy_sha)
            })
            .await??;

            let script = updater::generate_swap_script(
                std::process::id(),
                &clean_target,
                &staged_exe,
                &stage_dir,
            );
            let script_path = stage_dir.join("rainstaller-swap.cmd");
            let script_path_write = script_path.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                let mut file = File::create(&script_path_write)
                    .map_err(|err| error::map_io_error(err, &script_path_write))?;
                file.write_all(script.as_bytes())
                    .map_err(|err| error::map_io_error(err, &script_path_write))?;
                file.sync_all()
                    .map_err(|err| error::map_io_error(err, &script_path_write))?;
                Ok(())
            })
            .await??;

            let new_applied = AppliedUpdate {
                version: pending.version.clone(),
                notes: pending.notes.clone(),
                published_at: pending.published_at.clone(),
            };
            let (prev_applied, prev_pending) = self
                .updater_store
                .update_async(move |state| {
                    let prev_applied = state.applied.replace(new_applied);
                    let prev_pending = state.pending.take();
                    (prev_applied, prev_pending)
                })
                .await?;

            if let Err(err) = self.updater.launch_swap(script_path).await {
                let _ = self
                    .updater_store
                    .update_async(move |state| {
                        state.applied = prev_applied;
                        state.pending = prev_pending;
                    })
                    .await;
                return Err(err);
            }

            stage_guard.disarm();
            Ok(())
        }
        .await;

        if let Err(err) = install_res {
            self.emit_update_status(&AppUpdateStatus::Failed {
                message: err.to_string(),
                retryable_info,
            });
            return Err(err);
        }

        Ok(())
    }

    pub async fn mark_update_announced(&self, version: &str) -> Result<()> {
        let announced = version.trim().to_string();
        self.updater_store
            .update_async(move |state| {
                state.announced_version = Some(announced);
            })
            .await
    }

    pub async fn get_updater_announced_version(&self) -> Option<String> {
        self.updater_store.load_async().await.announced_version
    }

    pub async fn take_applied_update(
        &self,
        current_version: &str,
    ) -> Result<Option<AppliedUpdate>> {
        let Some(applied) = self
            .updater_store
            .update_async(|state| state.applied.take())
            .await?
        else {
            return Ok(None);
        };
        if updater::versions_equal(&applied.version, current_version) {
            Ok(Some(applied))
        } else {
            Ok(None)
        }
    }

    pub async fn get_cached_release_notes(&self, current_version: &str) -> Option<AppliedUpdate> {
        let release = self.updater_store.load_async().await.cached_release?;
        if !updater::versions_equal(&release.latest_version, current_version) {
            return None;
        }
        let published_at =
            (!release.published_at.trim().is_empty()).then_some(release.published_at);
        Some(AppliedUpdate {
            version: release.latest_version,
            notes: release.notes,
            published_at,
        })
    }
}

fn resolve_status_for_release(
    current_version: &str,
    cached_release: Option<&UpdateInfo>,
    verified_pending: Option<PendingUpdate>,
    checked_at: Option<i64>,
) -> AppUpdateStatus {
    if let Some(release) = cached_release {
        let evaluated = updater::evaluate_cached_release(current_version, release);
        if evaluated.has_update {
            if let Some(pending) = verified_pending
                .filter(|p| updater::versions_equal(&p.version, &evaluated.latest_version))
            {
                AppUpdateStatus::Ready(pending)
            } else {
                AppUpdateStatus::Available(evaluated)
            }
        } else {
            AppUpdateStatus::UpToDate { checked_at }
        }
    } else if let Some(pending) = verified_pending {
        AppUpdateStatus::Ready(pending)
    } else {
        AppUpdateStatus::UpToDate { checked_at }
    }
}

pub(crate) fn remove_empty_dir_if_present(dir: &Path) {
    match fs::remove_dir(dir) {
        Ok(()) => {}
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) => {}
        Err(_) => {}
    }
}

pub(crate) fn remove_empty_tmp_dir(game_dir: &Path) {
    remove_empty_dir_if_present(&game_dir.join(".rainstaller").join("tmp"));
}

/// Game-local staging directory rooted at `<GameDir>\.rainstaller\tmp\<op-id>\`.
/// Removes `<op-id>` on explicit cleanup, normal return, error, or unwind.
pub struct StageDir {
    path: PathBuf,
    cleaned: bool,
}

impl StageDir {
    pub fn create(game_dir: &Path, op_id: &str) -> Result<Self> {
        if op_id.is_empty()
            || op_id.contains(['/', '\\', '\0'])
            || op_id.contains("..")
            || op_id == "."
        {
            return Err(AppError::InvalidInput("invalid op_id".into()));
        }
        let path = game_dir.join(".rainstaller").join("tmp").join(op_id);
        fs::create_dir_all(&path)?;
        Ok(Self {
            path,
            cleaned: false,
        })
    }

    pub async fn create_async(game_dir: PathBuf, op_id: String) -> Result<Self> {
        tokio::task::spawn_blocking(move || Self::create(&game_dir, &op_id)).await?
    }

    pub async fn create_cancellable(
        game_dir: PathBuf,
        op_id: String,
        token: &CancellationToken,
    ) -> Result<Self> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let token_bg = token.clone();
        let mut handle = tokio::task::spawn_blocking(move || {
            if token_bg.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            let stage = Self::create(&game_dir, &op_id)?;
            if token_bg.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            Ok(stage)
        });
        tokio::select! {
            biased;
            _ = token.cancelled() => {
                if let Ok(Ok(stage)) = handle.await {
                    let _ = stage.cleanup_async().await;
                }
                Err(AppError::Cancelled)
            }
            res = &mut handle => res?,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cleanup(mut self) -> Result<()> {
        self.cleaned = true;
        let res = match fs::remove_dir_all(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::Io(err)),
        };
        if let Some(tmp_dir) = self.path.parent() {
            remove_empty_dir_if_present(tmp_dir);
        }
        res
    }

    pub async fn cleanup_async(self) -> Result<()> {
        tokio::task::spawn_blocking(move || self.cleanup()).await?
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        if !self.cleaned {
            let _ = fs::remove_dir_all(&self.path);
            if let Some(tmp_dir) = self.path.parent() {
                remove_empty_dir_if_present(tmp_dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join(format!("test-stage-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create test root");
        dir
    }

    #[test]
    fn stage_dir_rejects_invalid_op_ids() {
        let root = unique_test_dir("invalid");
        for bad in ["", ".", "..", "a/b", "a\\b", "../escape", "a\0b"] {
            let err = StageDir::create(&root, bad)
                .err()
                .expect("invalid op_id must fail");
            assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_dir_explicit_cleanup_removes_directory() {
        let root = unique_test_dir("cleanup");
        let stage = StageDir::create(&root, "op-001").expect("create stage");
        let stage_path = stage.path().to_path_buf();
        assert_eq!(
            stage_path,
            root.join(".rainstaller").join("tmp").join("op-001")
        );
        fs::write(stage_path.join("payload.bin"), b"data").expect("write payload");
        stage.cleanup().expect("cleanup stage");
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_dir_drop_removes_directory() {
        let root = unique_test_dir("drop");
        let stage_path = {
            let stage = StageDir::create(&root, "op-002").expect("create stage");
            let path = stage.path().to_path_buf();
            fs::write(path.join("partial.bin"), b"partial").expect("write partial");
            assert!(path.exists());
            path
        };
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stage_dir_create_and_cleanup_async() {
        let root = unique_test_dir("async");
        let stage = StageDir::create_async(root.clone(), "op-async".into())
            .await
            .expect("create async");
        let stage_path = stage.path().to_path_buf();
        assert!(stage_path.exists());
        stage.cleanup_async().await.expect("cleanup async");
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stage_dir_create_cancellable_honors_cancelled_token() {
        let root = unique_test_dir("cancel");
        let token = CancellationToken::new();
        token.cancel();
        let err = StageDir::create_cancellable(root.clone(), "op-cancel".into(), &token)
            .await
            .err()
            .expect("cancelled token must fail");
        assert!(matches!(err, AppError::Cancelled));
        assert!(
            !root
                .join(".rainstaller")
                .join("tmp")
                .join("op-cancel")
                .exists()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn core_engine_full_lifecycle_end_to_end() {
        use sha2::{Digest, Sha256};
        use std::{collections::BTreeMap, io::Write, sync::Mutex};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

        fn sha256_hex(data: &[u8]) -> String {
            let mut h = Sha256::new();
            h.update(data);
            hex::encode(h.finalize())
        }

        fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut writer = ZipWriter::new(&mut buf);
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                for (name, data) in entries {
                    writer.start_file(*name, opts).expect("start entry");
                    writer.write_all(data).expect("write entry");
                }
                writer.finish().expect("finish zip");
            }
            buf.into_inner()
        }

        let tmp = tempfile::TempDir::new().expect("temp dir");
        let base_dir = tmp.path().join("appcfg");
        let steam_root = tmp.path().join("steam");
        let steam_apps = steam_root.join("steamapps");
        let game_dir = steam_apps.join("common").join("Risk of Rain 2");
        fs::create_dir_all(&base_dir).expect("base dir");
        fs::create_dir_all(&game_dir).expect("game dir");
        fs::write(game_dir.join("Risk of Rain 2.exe"), b"exe").expect("write exe");
        fs::write(
            steam_apps.join("libraryfolders.vdf"),
            format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} }}",
                steam_root.to_string_lossy().replace('\\', "\\\\")
            ),
        )
        .expect("write vdf");

        let zip_v1 = make_zip(&[
            ("plugins/sample.dll", b"sample-dll-v1"),
            ("config/sample.cfg", b"cfg-v1"),
        ]);
        let zip_v2 = make_zip(&[
            ("plugins/sample.dll", b"sample-dll-v2"),
            ("config/sample.cfg", b"cfg-v2"),
        ]);

        let catalog_body: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let make_catalog = |version: &str, url: String, archive: &[u8]| Catalog {
            schema_version: 2,
            catalog_id: "e2e".into(),
            catalog_name: "E2E".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![Game {
                id: "ror2".into(),
                name: "Risk of Rain 2".into(),
                detect: GameDetect {
                    steam_app_id: Some(632360),
                    steam_folder_name: Some("Risk of Rain 2".into()),
                    executable: "Risk of Rain 2.exe".into(),
                },
            }],
            mods: vec![Mod {
                id: "sample-mod".into(),
                game_id: "ror2".into(),
                name: "Sample Mod".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: version.into(),
                role: Some("mod".into()),
                tags: vec![],
                min_app_version: None,
                requires: vec![],
                conflicts: vec![],
                recommends: vec![],
                download: ModDownload {
                    urls: vec![url],
                    filename: "sample.zip".into(),
                    size_bytes: archive.len() as u64,
                    sha256: sha256_hex(archive),
                },
                install: ModInstall {
                    install_type: "archive".into(),
                    target_dir: "BepInEx".into(),
                    target_name: None,
                    archive_root: None,
                    strip_components: 0,
                    exclude: vec![],
                    preserve_paths: vec!["BepInEx/config/*.cfg".into()],
                },
                unsupported_strategy: false,
                requires_app_update: false,
            }],
        };

        // Catalog validation requires https:// download.url; serve valid https URLs over HTTP catalog endpoint.
        *catalog_body.lock().expect("lock") = serde_json::to_vec(&make_catalog(
            "1.0.0",
            "https://example.invalid/mod-v1.zip".into(),
            &zip_v1,
        ))
        .expect("serialize catalog");

        let server_cat = catalog_body.clone();
        let z1 = zip_v1.clone();
        let z2 = zip_v2.clone();
        let server_task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let server_cat = server_cat.clone();
                let z1 = z1.clone();
                let z2 = z2.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = match sock.read(&mut buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let body = match path {
                        "/catalog.json" => Some(server_cat.lock().expect("lock").clone()),
                        "/mod-v1.zip" => Some(z1),
                        "/mod-v2.zip" => Some(z2),
                        _ => None,
                    };
                    if let Some(body) = body {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                    } else {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });

        let cfg_store = ConfigStore::new(base_dir.clone());
        let cat_client =
            CatalogClient::with_http_allowed_for_tests(cfg_store.catalog_cache_path(), USER_AGENT)
                .expect("cat client");
        let downloader = Downloader::with_http_allowed_for_tests(USER_AGENT).expect("downloader");
        let steam_det = SteamDetector::with_root(steam_root);
        let engine = CoreEngine::with_test_deps(base_dir, steam_det, cat_client, downloader);
        let mut events_rx = engine.subscribe_events();

        // Reject game_folders patch via update_settings.
        let mut bad_folders = BTreeMap::new();
        bad_folders.insert("ror2".to_string(), Some(game_dir.clone()));
        let err = engine
            .update_settings(ConfigPatch {
                game_folders: Some(bad_folders),
                ..Default::default()
            })
            .await
            .expect_err("game_folders patch must be rejected");
        assert!(matches!(err, AppError::Validation { .. }));

        engine
            .update_settings(ConfigPatch {
                catalog_url: Some(format!("http://{addr}/catalog.json")),
                ..Default::default()
            })
            .await
            .expect("update catalog url");

        let fetch = engine
            .fetch_catalog(false, CancellationToken::new())
            .await
            .expect("fetch catalog");
        assert_eq!(fetch.source, CatalogSource::Remote);
        let meta = engine.get_catalog_meta().await.expect("meta");
        assert_eq!(meta.game_count, 1);
        assert_eq!(meta.mod_count, 1);

        // Point active catalog's download URL to the loopback test server for real downloads.
        *engine.current_catalog.write().await = Some(make_catalog(
            "1.0.0",
            format!("http://{addr}/mod-v1.zip"),
            &zip_v1,
        ));

        let detected = engine.detect_game_folder("ror2").await.expect("detect");
        assert_eq!(detected.path.as_deref(), Some(game_dir.as_path()));
        engine
            .set_game_folder("ror2", game_dir.clone())
            .await
            .expect("set game folder");
        assert!(
            engine
                .verify_game_folder("ror2")
                .await
                .expect("verify folder")
        );

        let res = engine
            .install_mod("ror2", "sample-mod", CancellationToken::new())
            .await
            .expect("install");
        assert_eq!(res.installed, vec!["sample-mod"]);

        let dll_path = game_dir.join("BepInEx/plugins/sample.dll");
        let cfg_path = game_dir.join("BepInEx/config/sample.cfg");
        assert_eq!(fs::read(&dll_path).expect("read dll"), b"sample-dll-v1");
        assert_eq!(
            engine.get_game_state("ror2").await.expect("state").mods["sample-mod"].status,
            ModStatus::Ok
        );

        // User modifies preserved config.
        fs::write(&cfg_path, b"user-cfg").expect("edit cfg");

        engine
            .disable_mod("ror2", "sample-mod", false, CancellationToken::new())
            .await
            .expect("disable");
        assert!(!dll_path.exists());
        assert!(cfg_path.exists());

        engine
            .enable_mod("ror2", "sample-mod", false, CancellationToken::new())
            .await
            .expect("enable");
        assert_eq!(fs::read(&dll_path).expect("read dll"), b"sample-dll-v1");

        let vr = engine
            .verify_mod_integrity("ror2", "sample-mod", CancellationToken::new())
            .await
            .expect("verify");
        assert!(vr.ok);
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/sample.cfg"]);

        // Delete DLL -> Drifted -> repair -> Ok.
        fs::remove_file(&dll_path).expect("delete dll");
        assert_eq!(
            engine.get_game_state("ror2").await.expect("state").mods["sample-mod"].status,
            ModStatus::Drifted
        );
        engine
            .repair_mod("ror2", "sample-mod", CancellationToken::new())
            .await
            .expect("repair");
        assert_eq!(fs::read(&dll_path).expect("read dll"), b"sample-dll-v1");
        assert_eq!(fs::read(&cfg_path).expect("read cfg"), b"user-cfg");
        assert_eq!(
            engine.get_game_state("ror2").await.expect("state").mods["sample-mod"].status,
            ModStatus::Ok
        );

        // Switch catalog to 2.0.0, verify fetch_catalog picks it up, then point download to loopback.
        *catalog_body.lock().expect("lock") = serde_json::to_vec(&make_catalog(
            "2.0.0",
            "https://example.invalid/mod-v2.zip".into(),
            &zip_v2,
        ))
        .expect("serialize catalog v2");
        let fetch_v2 = engine
            .fetch_catalog(true, CancellationToken::new())
            .await
            .expect("fetch v2");
        assert_eq!(fetch_v2.catalog.expect("v2 cat").mods[0].version, "2.0.0");
        *engine.current_catalog.write().await = Some(make_catalog(
            "2.0.0",
            format!("http://{addr}/mod-v2.zip"),
            &zip_v2,
        ));
        engine
            .update_mod("ror2", "sample-mod", CancellationToken::new())
            .await
            .expect("update");
        assert_eq!(fs::read(&dll_path).expect("read dll v2"), b"sample-dll-v2");
        assert_eq!(
            fs::read(&cfg_path).expect("read cfg preserved"),
            b"user-cfg"
        );

        // Uninstall keeping modified config.
        engine
            .uninstall_mod("ror2", "sample-mod", false, false, CancellationToken::new())
            .await
            .expect("uninstall");
        assert!(!dll_path.exists());
        assert_eq!(fs::read(&cfg_path).expect("read kept cfg"), b"user-cfg");

        // Zero leftovers in .rainstaller/tmp/.
        let tmp_dir = game_dir.join(".rainstaller").join("tmp");
        if tmp_dir.exists() {
            let entries: Vec<_> = fs::read_dir(&tmp_dir).expect("read tmp").collect();
            assert!(entries.is_empty(), "leftover tmp entries: {entries:?}");
        }

        // Verify key CoreEvent variants were emitted.
        let mut saw_catalog = false;
        let mut saw_progress = false;
        let mut saw_done = false;
        let mut saw_state = false;
        while let Ok(evt) = events_rx.try_recv() {
            match evt {
                CoreEvent::CatalogSource {
                    source: CatalogSource::Remote,
                } => saw_catalog = true,
                CoreEvent::DownloadProgress(_) => saw_progress = true,
                CoreEvent::ModOp { stage, .. } if stage == "done" => saw_done = true,
                CoreEvent::StateChanged { .. } => saw_state = true,
                _ => {}
            }
        }
        assert!(saw_catalog, "expected CatalogSource event");
        assert!(saw_progress, "expected DownloadProgress event");
        assert!(saw_done, "expected ModOp done event");
        assert!(saw_state, "expected StateChanged event");

        server_task.abort();
    }

    #[test]
    fn stage_dir_cleanup_and_drop_remove_empty_tmp_but_keep_non_empty_tmp() {
        let root = unique_test_dir("tmp-prune");
        let tmp_dir = root.join(".rainstaller").join("tmp");
        let first = StageDir::create(&root, "op-1").expect("create first");
        let second = StageDir::create(&root, "op-2").expect("create second");

        first.cleanup().expect("cleanup first");
        assert!(tmp_dir.exists(), "sibling stage keeps tmp dir present");
        assert!(second.path().exists());

        drop(second);
        assert!(!tmp_dir.exists(), "dropping last stage removes empty tmp");

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn core_engine_launch_game_rejects_unconfigured_deleted_and_busy_without_steam() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let tmp = tempfile::TempDir::new().expect("temp dir");
        let base_dir = tmp.path().join("cfg");
        let game_dir = tmp.path().join("game");
        fs::create_dir_all(&base_dir).expect("base dir");
        fs::create_dir_all(&game_dir).expect("game dir");
        fs::write(game_dir.join("Game.exe"), b"exe").expect("write exe");

        let cfg_store = ConfigStore::new(base_dir.clone());
        let cat_client =
            CatalogClient::with_http_allowed_for_tests(cfg_store.catalog_cache_path(), USER_AGENT)
                .expect("cat client");
        let downloader = Downloader::with_http_allowed_for_tests(USER_AGENT).expect("downloader");
        let steam_det = SteamDetector::with_root(tmp.path().join("no-steam"));
        let engine = CoreEngine::with_test_deps(base_dir, steam_det, cat_client, downloader);

        *engine.current_catalog.write().await = Some(Catalog {
            schema_version: 2,
            catalog_id: "launch".into(),
            catalog_name: "Launch".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![Game {
                id: "test-game".into(),
                name: "Test Game".into(),
                detect: GameDetect {
                    steam_app_id: Some(632360),
                    steam_folder_name: Some("Test Game".into()),
                    executable: "Game.exe".into(),
                },
            }],
            mods: vec![],
        });

        // 1. Unconfigured game folder rejects without Steam launch.
        let opener_called = Arc::new(AtomicBool::new(false));
        let oc = opener_called.clone();
        let err = engine
            .launch_game_with(
                "test-game",
                |_, _, _| Ok(()),
                move |_| {
                    oc.store(true, Ordering::SeqCst);
                    Ok(())
                },
            )
            .await
            .expect_err("unconfigured folder must fail");
        assert!(matches!(err, AppError::GameExeMissing { .. }));
        assert!(!opener_called.load(Ordering::SeqCst));

        // 2. Deleted override folder rejects without Steam launch.
        engine
            .set_game_folder("test-game", game_dir.clone())
            .await
            .expect("set folder");
        fs::remove_dir_all(&game_dir).expect("delete folder");
        let oc = opener_called.clone();
        let err = engine
            .launch_game_with(
                "test-game",
                |_, _, _| Ok(()),
                move |_| {
                    oc.store(true, Ordering::SeqCst);
                    Ok(())
                },
            )
            .await
            .expect_err("deleted folder must fail");
        assert!(matches!(err, AppError::GameExeMissing { .. }));
        assert!(!opener_called.load(Ordering::SeqCst));

        // 3. Busy game lock rejects launch without invoking spawner or opener.
        fs::create_dir_all(&game_dir).expect("recreate folder");
        fs::write(game_dir.join("Game.exe"), b"exe").expect("rewrite exe");
        let held_guard = engine
            .deploy
            .try_game_lock("test-game")
            .await
            .expect("lock");
        let oc = opener_called.clone();
        let err = engine
            .launch_game_with(
                "test-game",
                |_, _, _| panic!("must not spawn while busy"),
                move |_| {
                    oc.store(true, Ordering::SeqCst);
                    Ok(())
                },
            )
            .await
            .expect_err("busy game must reject launch");
        assert!(matches!(err, AppError::Busy(_)));
        assert!(!opener_called.load(Ordering::SeqCst));
        drop(held_guard);

        // 4. Auto mode on non-Steam folder returns NeedsLaunchChoice without spawning.
        assert!(!engine.is_game_steam_managed("test-game").await);
        let choice = engine
            .launch_game_with(
                "test-game",
                |_, _, _| panic!("must not spawn on NeedsLaunchChoice"),
                |_| panic!("must not open url on NeedsLaunchChoice"),
            )
            .await
            .expect("needs choice ok");
        assert_eq!(choice, LaunchOutcome::NeedsLaunchChoice);

        // 5. Direct mode with custom args spawns detached with parsed argv and no Steam fallback.
        let mut opts_map = std::collections::BTreeMap::new();
        opts_map.insert(
            "test-game".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Direct,
                args: r#"--windowed -dir C:\Games\Test"#.into(),
            }),
        );
        engine
            .update_settings(ConfigPatch {
                game_launch_options: Some(opts_map),
                ..ConfigPatch::default()
            })
            .await
            .expect("save direct launch opts");

        let spawned_args = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sa = spawned_args.clone();
        let oc = opener_called.clone();
        let gd_expected = game_dir.clone();
        let direct = engine
            .launch_game_with(
                "test-game",
                move |exe, cwd, args| {
                    assert_eq!(exe, gd_expected.join("Game.exe"));
                    assert_eq!(cwd, gd_expected);
                    *sa.lock().expect("lock") = args.to_vec();
                    Ok(())
                },
                move |_| {
                    oc.store(true, Ordering::SeqCst);
                    Ok(())
                },
            )
            .await
            .expect("direct launch ok");
        assert_eq!(direct, LaunchOutcome::DirectExe);
        assert_eq!(
            *spawned_args.lock().expect("lock"),
            vec!["--windowed", "-dir", r"C:\Games\Test"]
        );
        assert!(!opener_called.load(Ordering::SeqCst));

        // 6. Steam mode opens steam://rungameid/<appId>.
        let mut steam_map = std::collections::BTreeMap::new();
        steam_map.insert(
            "test-game".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Steam,
                args: String::new(),
            }),
        );
        engine
            .update_settings(ConfigPatch {
                game_launch_options: Some(steam_map),
                ..ConfigPatch::default()
            })
            .await
            .expect("save steam launch opts");

        let opened_url = Arc::new(std::sync::Mutex::new(None::<String>));
        let ou = opened_url.clone();
        let steam_res = engine
            .launch_game_with(
                "test-game",
                |_, _, _| panic!("steam mode must not spawn exe"),
                move |url| {
                    *ou.lock().expect("lock") = Some(url.to_string());
                    Ok(())
                },
            )
            .await
            .expect("steam launch ok");
        assert_eq!(steam_res, LaunchOutcome::Steam);
        assert_eq!(
            opened_url.lock().expect("lock").as_deref(),
            Some("steam://rungameid/632360")
        );

        // 7. Auto mode on an ACF-managed Steam folder launches directly via Steam.
        let steam_root = tmp.path().join("Steam");
        let steam_game_dir = steam_root.join("steamapps").join("common").join("TestGame");
        fs::create_dir_all(&steam_game_dir).expect("mkdir steam game");
        fs::write(steam_game_dir.join("Game.exe"), b"exe").expect("write steam exe");
        fs::write(
            steam_root.join("steamapps").join("appmanifest_632360.acf"),
            "\"AppState\" { \"installdir\" \"TestGame\" }\n",
        )
        .expect("write acf");
        let base_dir2 = tmp.path().join("cfg2");
        fs::create_dir_all(&base_dir2).expect("cfg2");
        let cfg_store2 = ConfigStore::new(base_dir2.clone());
        let cat_client2 =
            CatalogClient::with_http_allowed_for_tests(cfg_store2.catalog_cache_path(), USER_AGENT)
                .expect("cat client 2");
        let downloader2 = Downloader::with_http_allowed_for_tests(USER_AGENT).expect("dl 2");
        let engine2 = CoreEngine::with_test_deps(
            base_dir2,
            SteamDetector::with_root(steam_root),
            cat_client2,
            downloader2,
        );
        *engine2.current_catalog.write().await = engine.current_catalog.read().await.clone();
        assert!(engine2.is_game_steam_managed("test-game").await);
        let opened2 = Arc::new(std::sync::Mutex::new(None::<String>));
        let o2 = opened2.clone();
        let auto_steam = engine2
            .launch_game_with(
                "test-game",
                |_, _, _| panic!("steam-managed auto must not spawn"),
                move |url| {
                    *o2.lock().expect("lock") = Some(url.to_string());
                    Ok(())
                },
            )
            .await
            .expect("auto steam ok");
        assert_eq!(auto_steam, LaunchOutcome::Steam);
        assert_eq!(
            opened2.lock().expect("lock").as_deref(),
            Some("steam://rungameid/632360")
        );
    }
}
