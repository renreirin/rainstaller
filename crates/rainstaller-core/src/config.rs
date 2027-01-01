use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::{AppError, Result, map_io_error};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const MAX_TMP_ATTEMPTS: usize = 128;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const USER_AGENT: &str = concat!("Rainstaller/", env!("CARGO_PKG_VERSION"));
pub const DEFAULT_CATALOG_URL: &str = "https://dl.reir.in/rainstaller/v2/catalog.json";
pub const LEGACY_JSDELIVR_CATALOG_URL: &str =
    "https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json";
pub const CONFIG_SCHEMA_VERSION: u32 = 1;
pub const SIDEBAR_WIDTH_MIN: f32 = 80.0;
pub const SIDEBAR_WIDTH_DEFAULT: f32 = 184.0;
pub const SIDEBAR_WIDTH_MAX: f32 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    #[default]
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Mica,
    MicaAlt,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSort {
    #[default]
    Default,
    Name,
    Status,
    Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSortDir {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_rect: Option<PhysicalRect>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

const MIN_VISIBLE_INTERSECTION_PX: f32 = 80.0;

/// Validates saved window geometry against active display work areas.
/// Returns `None` when non-finite, undersized, or lacking visible overlap with any work area.
pub fn validate_window_bounds(
    saved: &WindowBounds,
    work_areas: &[WorkArea],
    min_width: f32,
    min_height: f32,
) -> Option<WindowBounds> {
    if !saved.x.is_finite()
        || !saved.y.is_finite()
        || !saved.width.is_finite()
        || !saved.height.is_finite()
        || !min_width.is_finite()
        || !min_height.is_finite()
        || min_width <= 0.0
        || min_height <= 0.0
        || saved.width < min_width
        || saved.height < min_height
    {
        return None;
    }

    let mut best: Option<(f32, WorkArea)> = None;
    for &wa in work_areas {
        if !wa.x.is_finite()
            || !wa.y.is_finite()
            || !wa.width.is_finite()
            || !wa.height.is_finite()
            || wa.width <= 0.0
            || wa.height <= 0.0
        {
            continue;
        }
        let inter_left = saved.x.max(wa.x);
        let inter_right = (saved.x + saved.width).min(wa.x + wa.width);
        let inter_top = saved.y.max(wa.y);
        let inter_bottom = (saved.y + saved.height).min(wa.y + wa.height);
        let inter_w = (inter_right - inter_left).max(0.0);
        let inter_h = (inter_bottom - inter_top).max(0.0);
        let min_vis_w = MIN_VISIBLE_INTERSECTION_PX.min(wa.width);
        let min_vis_h = MIN_VISIBLE_INTERSECTION_PX.min(wa.height);
        if inter_w < min_vis_w || inter_h < min_vis_h {
            continue;
        }
        let area = inter_w * inter_h;
        if best.is_none_or(|(best_area, _)| area > best_area) {
            best = Some((area, wa));
        }
    }

    let (_, wa) = best?;
    let width = saved.width.min(wa.width);
    let height = saved.height.min(wa.height);
    if width < min_width || height < min_height {
        return None;
    }
    let x = saved.x.clamp(wa.x, wa.x + wa.width - width);
    let y = saved.y.clamp(wa.y, wa.y + wa.height - height);
    Some(WindowBounds {
        x,
        y,
        width,
        height,
        maximized: saved.maximized,
        normal_rect: None,
    })
}

const MIN_VISIBLE_PHYSICAL_INTERSECTION_PX: i64 = 80;

/// Validates and clamps a saved Win32 workspace-coordinate rect against active monitor work areas.
/// Returns `None` when degenerate, undersized, or lacking visible overlap with any active work area.
pub fn validate_physical_rect(
    rect: PhysicalRect,
    work_areas: &[PhysicalRect],
    min_width: i32,
    min_height: i32,
) -> Option<PhysicalRect> {
    if min_width <= 0 || min_height <= 0 || work_areas.is_empty() {
        return None;
    }
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    if width < min_width || height < min_height {
        return None;
    }

    let r_left = i64::from(rect.left);
    let r_top = i64::from(rect.top);
    let r_right = i64::from(rect.right);
    let r_bottom = i64::from(rect.bottom);

    let mut best: Option<(i128, PhysicalRect)> = None;
    for &wa in work_areas {
        let wa_left = i64::from(wa.left);
        let wa_top = i64::from(wa.top);
        let wa_right = i64::from(wa.right);
        let wa_bottom = i64::from(wa.bottom);
        let wa_w = wa_right - wa_left;
        let wa_h = wa_bottom - wa_top;
        if wa_w <= 0 || wa_h <= 0 {
            continue;
        }
        let inter_w = (r_right.min(wa_right) - r_left.max(wa_left)).max(0);
        let inter_h = (r_bottom.min(wa_bottom) - r_top.max(wa_top)).max(0);
        if inter_w < MIN_VISIBLE_PHYSICAL_INTERSECTION_PX.min(wa_w)
            || inter_h < MIN_VISIBLE_PHYSICAL_INTERSECTION_PX.min(wa_h)
        {
            continue;
        }
        let area = i128::from(inter_w) * i128::from(inter_h);
        if best.is_none_or(|(best_area, _)| area > best_area) {
            best = Some((area, wa));
        }
    }

    let (_, wa) = best?;
    let wa_left = i64::from(wa.left);
    let wa_top = i64::from(wa.top);
    let wa_right = i64::from(wa.right);
    let wa_bottom = i64::from(wa.bottom);
    let wa_w = wa_right - wa_left;
    let wa_h = wa_bottom - wa_top;

    let clamped_w = i64::from(width).min(wa_w);
    let clamped_h = i64::from(height).min(wa_h);
    if clamped_w < i64::from(min_width) || clamped_h < i64::from(min_height) {
        return None;
    }

    let min_vis_w = MIN_VISIBLE_PHYSICAL_INTERSECTION_PX.min(wa_w);
    let min_vis_bar = MIN_VISIBLE_PHYSICAL_INTERSECTION_PX.min(wa_h);

    let min_left = wa_left + min_vis_w - clamped_w;
    let max_left = (wa_right - min_vis_w).max(min_left);
    let left = r_left.clamp(min_left, max_left);
    let right = left + clamped_w;

    let max_top = (wa_bottom - min_vis_bar).max(wa_top);
    let top = r_top.clamp(wa_top, max_top);
    let bottom = top + clamped_h;

    Some(PhysicalRect {
        left: i32::try_from(left).ok()?,
        top: i32::try_from(top).ok()?,
        right: i32::try_from(right).ok()?,
        bottom: i32::try_from(bottom).ok()?,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    #[default]
    Auto,
    Steam,
    Direct,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLaunchOptions {
    #[serde(default)]
    pub mode: LaunchMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
}

impl GameLaunchOptions {
    pub fn is_default(&self) -> bool {
        self.mode == LaunchMode::Auto && self.args.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default = "default_true")]
    pub animations: bool,
    #[serde(default = "default_catalog_url")]
    pub catalog_url: String,
    #[serde(default)]
    pub game_folders: BTreeMap<String, PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<WindowBounds>,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<f32>,
    #[serde(default)]
    pub backdrop_mode: Backdrop,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_true")]
    pub auto_download_updates: bool,
    #[serde(default = "default_true")]
    pub show_whats_new: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_update_version: Option<String>,
    #[serde(default)]
    pub mod_sort: ModSort,
    #[serde(default)]
    pub mod_sort_dir: ModSortDir,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub game_launch_options: BTreeMap<String, GameLaunchOptions>,
}

fn default_true() -> bool {
    true
}

fn default_catalog_url() -> String {
    DEFAULT_CATALOG_URL.to_string()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            theme: Theme::default(),
            animations: true,
            catalog_url: DEFAULT_CATALOG_URL.to_string(),
            game_folders: BTreeMap::new(),
            window_bounds: None,
            sidebar_collapsed: false,
            sidebar_width: None,
            backdrop_mode: Backdrop::default(),
            auto_check_updates: true,
            auto_download_updates: true,
            show_whats_new: true,
            dismissed_update_version: None,
            mod_sort: ModSort::default(),
            mod_sort_dir: ModSortDir::default(),
            game_launch_options: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub theme: Option<Theme>,
    pub animations: Option<bool>,
    pub catalog_url: Option<String>,
    pub game_folders: Option<BTreeMap<String, Option<PathBuf>>>,
    pub window_bounds: Option<WindowBounds>,
    pub sidebar_collapsed: Option<bool>,
    pub sidebar_width: Option<f32>,
    pub backdrop_mode: Option<Backdrop>,
    pub auto_check_updates: Option<bool>,
    pub auto_download_updates: Option<bool>,
    pub show_whats_new: Option<bool>,
    pub dismissed_update_version: Option<Option<String>>,
    pub mod_sort: Option<ModSort>,
    pub mod_sort_dir: Option<ModSortDir>,
    pub game_launch_options: Option<BTreeMap<String, Option<GameLaunchOptions>>>,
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

/// Writes `data` to a unique temporary file in the same directory as `path`,
/// syncs it to disk, closes the handle, and atomically replaces `path`.
pub fn write_file_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(AppError::InvalidInput("empty target path".into()));
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::InvalidInput("target path has no file name".into()))?;

    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
            parent
        }
        _ => Path::new("."),
    };

    let pid = std::process::id();
    let mut created = None;
    for _ in 0..MAX_TMP_ATTEMPTS {
        let counter = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!("{}.{pid}.{counter}.tmp", file_name.to_string_lossy());
        let tmp_path = dir.join(tmp_name);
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

    let (tmp_path, mut file) = created.ok_or_else(|| {
        AppError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary file",
        ))
    })?;
    let mut guard = TempFileGuard::new(tmp_path.clone());

    file.write_all(data)
        .map_err(|err| map_io_error(err, &tmp_path))?;
    file.sync_all()
        .map_err(|err| map_io_error(err, &tmp_path))?;
    // Close the file handle before rename (required on Windows).
    drop(file);

    fs::rename(&tmp_path, path).map_err(|err| map_io_error(err, path))?;
    guard.disarm();
    Ok(())
}

fn normalize_config(cfg: &mut Config) -> Result<()> {
    if cfg.schema_version == 0 {
        cfg.schema_version = CONFIG_SCHEMA_VERSION;
    } else if cfg.schema_version != CONFIG_SCHEMA_VERSION {
        return Err(AppError::SchemaUnsupported {
            found: cfg.schema_version,
            supported: CONFIG_SCHEMA_VERSION,
            message: format!(
                "unsupported config schema version {}; supported version is {}",
                cfg.schema_version, CONFIG_SCHEMA_VERSION
            ),
        });
    }
    let trimmed_url = cfg.catalog_url.trim();
    if trimmed_url.is_empty() || trimmed_url.eq_ignore_ascii_case(LEGACY_JSDELIVR_CATALOG_URL) {
        cfg.catalog_url = DEFAULT_CATALOG_URL.to_string();
    }
    cfg.sidebar_width = cfg
        .sidebar_width
        .filter(|w| w.is_finite())
        .map(|w| w.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
    cfg.dismissed_update_version = cfg
        .dismissed_update_version
        .take()
        .map(|ver| ver.trim().to_string())
        .filter(|ver| !ver.is_empty());
    cfg.game_launch_options.retain(|game_id, opts| {
        if game_id.trim().is_empty() {
            return false;
        }
        opts.args = opts.args.trim().to_string();
        !opts.is_default()
    });
    Ok(())
}

fn load_config_sync(path: &Path) -> Result<Config> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(err) => return Err(map_io_error(err, path)),
    };

    let mut cfg: Config = toml::from_str(&raw)
        .map_err(|err| AppError::InvalidInput(format!("parse config {}: {err}", path.display())))?;
    normalize_config(&mut cfg)?;
    Ok(cfg)
}

fn save_config_sync(path: &Path, cfg: &mut Config) -> Result<()> {
    normalize_config(cfg)?;
    let mut encoded = toml::to_string_pretty(cfg)
        .map_err(|err| AppError::InvalidInput(format!("encode config: {err}")))?;
    if !encoded.ends_with('\n') {
        encoded.push('\n');
    }
    write_file_atomic(path, encoded.as_bytes())
}

#[derive(Clone)]
pub struct ConfigStore {
    base_dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl ConfigStore {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn default_store() -> Result<Self> {
        let dir = dirs::config_dir().ok_or_else(|| AppError::NotFound {
            resource: "config_dir".into(),
            message: "unable to resolve OS user config directory".into(),
        })?;
        Ok(Self::new(dir.join("Rainstaller")))
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn config_path(&self) -> PathBuf {
        self.base_dir.join("config.toml")
    }

    pub fn catalog_cache_path(&self) -> PathBuf {
        self.base_dir.join("catalog-cache.json")
    }

    pub fn state_path(&self) -> PathBuf {
        self.base_dir.join("state.json")
    }

    pub async fn load(&self) -> Result<Config> {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.config_path();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            load_config_sync(&path)
        })
        .await?
    }

    pub async fn save(&self, cfg: &Config) -> Result<()> {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.config_path();
        let mut cfg = cfg.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            save_config_sync(&path, &mut cfg)
        })
        .await?
    }

    pub async fn update(&self, patch: ConfigPatch) -> Result<Config> {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.config_path();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let mut cfg = load_config_sync(&path)?;
            if let Some(theme) = patch.theme {
                cfg.theme = theme;
            }
            if let Some(animations) = patch.animations {
                cfg.animations = animations;
            }
            if let Some(catalog_url) = patch.catalog_url {
                cfg.catalog_url = catalog_url;
            }
            if let Some(window_bounds) = patch.window_bounds {
                cfg.window_bounds = Some(window_bounds);
            }
            if let Some(sidebar_collapsed) = patch.sidebar_collapsed {
                cfg.sidebar_collapsed = sidebar_collapsed;
            }
            if let Some(sidebar_width) = patch.sidebar_width {
                cfg.sidebar_width = sidebar_width
                    .is_finite()
                    .then(|| sidebar_width.clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
            }
            if let Some(backdrop_mode) = patch.backdrop_mode {
                cfg.backdrop_mode = backdrop_mode;
            }
            if let Some(auto_check_updates) = patch.auto_check_updates {
                cfg.auto_check_updates = auto_check_updates;
            }
            if let Some(auto_download_updates) = patch.auto_download_updates {
                cfg.auto_download_updates = auto_download_updates;
            }
            if let Some(show_whats_new) = patch.show_whats_new {
                cfg.show_whats_new = show_whats_new;
            }
            if let Some(dismissed_update_version) = patch.dismissed_update_version {
                cfg.dismissed_update_version = dismissed_update_version
                    .map(|ver| ver.trim().to_string())
                    .filter(|ver| !ver.is_empty());
            }
            if let Some(mod_sort) = patch.mod_sort {
                cfg.mod_sort = mod_sort;
            }
            if let Some(mod_sort_dir) = patch.mod_sort_dir {
                cfg.mod_sort_dir = mod_sort_dir;
            }
            if let Some(game_folders) = patch.game_folders {
                for (game_id, folder) in game_folders {
                    match folder {
                        Some(p)
                            if !p.as_os_str().is_empty()
                                && p.to_str().is_none_or(|s| !s.trim().is_empty()) =>
                        {
                            cfg.game_folders.insert(game_id, p);
                        }
                        _ => {
                            cfg.game_folders.remove(&game_id);
                        }
                    }
                }
            }
            if let Some(game_launch_options) = patch.game_launch_options {
                for (game_id, opts) in game_launch_options {
                    match opts {
                        Some(mut opts) if !game_id.trim().is_empty() => {
                            opts.args = opts.args.trim().to_string();
                            if opts.is_default() {
                                cfg.game_launch_options.remove(&game_id);
                            } else {
                                cfg.game_launch_options.insert(game_id, opts);
                            }
                        }
                        _ => {
                            cfg.game_launch_options.remove(&game_id);
                        }
                    }
                }
            }
            save_config_sync(&path, &mut cfg)?;
            Ok(cfg)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use std::fs;
    use tempfile::TempDir;

    #[tokio::test]
    async fn load_missing_returns_defaults_without_creating_file() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        let cfg = store.load().await.expect("load missing");
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        assert_eq!(cfg.theme, Theme::Dark);
        assert_eq!(cfg.catalog_url, DEFAULT_CATALOG_URL);
        assert!(cfg.game_folders.is_empty());
        assert!(!store.config_path().exists());
    }

    #[tokio::test]
    async fn save_and_load_round_trip_and_no_tmp_or_vault_root() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        let mut cfg = Config {
            theme: Theme::Light,
            animations: false,
            catalog_url: "https://example.com/catalog.json".into(),
            ..Config::default()
        };
        cfg.game_folders
            .insert("ror2".into(), PathBuf::from("D:/Games/RoR2"));

        store.save(&cfg).await.expect("save config");
        let raw = fs::read_to_string(store.config_path()).expect("read config.toml");
        assert!(raw.ends_with('\n'));
        assert!(!raw.contains("vault_root"));
        assert!(!raw.contains("vaultRoot"));

        let loaded = store.load().await.expect("reload config");
        assert_eq!(loaded, cfg);

        let entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }

    #[tokio::test]
    async fn update_patches_fields_and_removes_game_folders() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        let mut folders = BTreeMap::new();
        folders.insert("ror2".into(), Some(PathBuf::from("C:/Games/RoR2")));
        folders.insert("valheim".into(), Some(PathBuf::from("D:/Games/Valheim")));
        let cfg = store
            .update(ConfigPatch {
                theme: Some(Theme::System),
                animations: Some(false),
                catalog_url: Some("   ".into()),
                game_folders: Some(folders),
                ..ConfigPatch::default()
            })
            .await
            .expect("initial patch");
        assert_eq!(cfg.theme, Theme::System);
        assert!(!cfg.animations);
        assert_eq!(cfg.catalog_url, DEFAULT_CATALOG_URL);
        assert_eq!(cfg.game_folders.len(), 2);

        let mut removals = BTreeMap::new();
        removals.insert("ror2".into(), None);
        removals.insert("valheim".into(), Some(PathBuf::from("")));
        let cfg2 = store
            .update(ConfigPatch {
                game_folders: Some(removals),
                ..ConfigPatch::default()
            })
            .await
            .expect("removal patch");
        assert_eq!(cfg2.theme, Theme::System);
        assert!(!cfg2.animations);
        assert!(cfg2.game_folders.is_empty());
    }

    #[tokio::test]
    async fn load_corrupt_toml_errors_without_modifying_file() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        let corrupt = "schema_version = [not valid toml\n";
        fs::write(store.config_path(), corrupt).expect("write corrupt");

        let err = store.load().await.expect_err("corrupt must fail");
        assert_eq!(err.code(), "ERR_VALIDATION");
        assert_eq!(
            fs::read_to_string(store.config_path()).expect("read back"),
            corrupt
        );
    }

    #[tokio::test]
    async fn load_unsupported_schema_version_errors() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            "schema_version = 9\ntheme = \"dark\"\n",
        )
        .expect("write unsupported");

        let err = store.load().await.expect_err("schema 9 must fail");
        assert!(matches!(
            err,
            AppError::SchemaUnsupported {
                found: 9,
                supported: CONFIG_SCHEMA_VERSION,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn load_zero_schema_version_normalizes_to_current() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            "schema_version = 0\ncatalog_url = \"\"\n",
        )
        .expect("write v0");

        let cfg = store.load().await.expect("v0 normalizes");
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        assert_eq!(cfg.catalog_url, DEFAULT_CATALOG_URL);
        assert_eq!(cfg.theme, Theme::Dark);
        assert!(cfg.animations);
    }

    #[tokio::test]
    async fn load_migrates_legacy_jsdelivr_url_and_keeps_custom() {
        assert_eq!(
            DEFAULT_CATALOG_URL,
            "https://dl.reir.in/rainstaller/v2/catalog.json"
        );
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            format!(
                "schema_version = 1\ncatalog_url = \"{}\"\n",
                LEGACY_JSDELIVR_CATALOG_URL.to_ascii_uppercase()
            ),
        )
        .expect("write legacy");
        let cfg = store.load().await.expect("legacy migrates");
        assert_eq!(cfg.catalog_url, DEFAULT_CATALOG_URL);

        let custom = "https://example.com/custom-catalog.json";
        fs::write(
            store.config_path(),
            format!("schema_version = 1\ncatalog_url = \"{custom}\"\n"),
        )
        .expect("write custom");
        let cfg = store.load().await.expect("custom kept");
        assert_eq!(cfg.catalog_url, custom);
    }

    #[test]
    fn write_file_atomic_rejects_empty_path_and_replaces_existing() {
        let err = write_file_atomic(Path::new(""), b"abc").expect_err("empty path must fail");
        assert!(matches!(err, AppError::InvalidInput(_)));

        let dir = TempDir::new().expect("temp dir");
        let target = dir.path().join("nested").join("data.txt");
        write_file_atomic(&target, b"first").expect("write first");
        write_file_atomic(&target, b"second").expect("write second");
        assert_eq!(fs::read(&target).expect("read"), b"second");

        let entries: Vec<_> = fs::read_dir(dir.path().join("nested"))
            .expect("read nested")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["data.txt".to_string()]);
    }

    #[tokio::test]
    async fn config_json_without_ui_fields_deserializes_to_defaults() {
        // Legacy pre-v0.1.4 JSON and TOML lacking window_bounds, sidebar_collapsed, backdrop_mode.
        let legacy_json = r#"{
            "schema_version": 1,
            "theme": "light",
            "animations": false,
            "catalog_url": "https://example.com/catalog.json",
            "game_folders": {}
        }"#;
        let from_json: Config = serde_json::from_str(legacy_json).expect("legacy json");
        assert_eq!(from_json.theme, Theme::Light);
        assert!(!from_json.animations);
        assert_eq!(from_json.window_bounds, None);
        assert!(!from_json.sidebar_collapsed);
        assert_eq!(from_json.sidebar_width, None);
        assert_eq!(from_json.backdrop_mode, Backdrop::Mica);

        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            "schema_version = 1\ntheme = \"dark\"\nanimations = true\n",
        )
        .expect("write legacy toml");
        let from_toml = store.load().await.expect("legacy toml");
        assert_eq!(from_toml.window_bounds, None);
        assert!(!from_toml.sidebar_collapsed);
        assert_eq!(from_toml.sidebar_width, None);
        assert_eq!(from_toml.backdrop_mode, Backdrop::Mica);
    }

    #[tokio::test]
    async fn config_round_trips_window_bounds_sidebar_and_backdrop() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        let bounds = WindowBounds {
            x: 120.0,
            y: 80.0,
            width: 1280.0,
            height: 820.0,
            maximized: true,
            normal_rect: None,
        };
        let patched = store
            .update(ConfigPatch {
                window_bounds: Some(bounds),
                sidebar_collapsed: Some(true),
                sidebar_width: Some(224.0),
                backdrop_mode: Some(Backdrop::MicaAlt),
                ..ConfigPatch::default()
            })
            .await
            .expect("patch ui prefs");
        assert_eq!(patched.window_bounds, Some(bounds));
        assert!(patched.sidebar_collapsed);
        assert_eq!(patched.sidebar_width, Some(224.0));
        assert_eq!(patched.backdrop_mode, Backdrop::MicaAlt);

        let reloaded = store.load().await.expect("reload ui prefs");
        assert_eq!(reloaded.window_bounds, Some(bounds));
        assert!(reloaded.sidebar_collapsed);
        assert_eq!(reloaded.sidebar_width, Some(224.0));
        assert_eq!(reloaded.backdrop_mode, Backdrop::MicaAlt);
    }

    #[tokio::test]
    async fn config_clamps_and_sanitizes_sidebar_width_on_load_and_save() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        // Out-of-range values written directly to disk clamp on load.
        fs::write(
            store.config_path(),
            "schema_version = 1\nsidebar_width = 12.0\n",
        )
        .expect("write low sidebar_width");
        assert_eq!(
            store.load().await.expect("load low").sidebar_width,
            Some(SIDEBAR_WIDTH_MIN)
        );

        fs::write(
            store.config_path(),
            "schema_version = 1\nsidebar_width = 999.0\n",
        )
        .expect("write high sidebar_width");
        assert_eq!(
            store.load().await.expect("load high").sidebar_width,
            Some(SIDEBAR_WIDTH_MAX)
        );

        fs::write(
            store.config_path(),
            "schema_version = 1\nsidebar_width = nan\n",
        )
        .expect("write nan sidebar_width");
        assert_eq!(store.load().await.expect("load nan").sidebar_width, None);

        // Save / update clamps low, clamps high, and drops non-finite values.
        let low = store
            .update(ConfigPatch {
                sidebar_width: Some(0.0),
                ..ConfigPatch::default()
            })
            .await
            .expect("save low");
        assert_eq!(low.sidebar_width, Some(SIDEBAR_WIDTH_MIN));
        assert_eq!(
            store.load().await.expect("reload low").sidebar_width,
            Some(SIDEBAR_WIDTH_MIN)
        );

        let high = store
            .update(ConfigPatch {
                sidebar_width: Some(500.0),
                ..ConfigPatch::default()
            })
            .await
            .expect("save high");
        assert_eq!(high.sidebar_width, Some(SIDEBAR_WIDTH_MAX));
        assert_eq!(
            store.load().await.expect("reload high").sidebar_width,
            Some(SIDEBAR_WIDTH_MAX)
        );

        let invalid = store
            .update(ConfigPatch {
                sidebar_width: Some(f32::INFINITY),
                ..ConfigPatch::default()
            })
            .await
            .expect("save inf");
        assert_eq!(invalid.sidebar_width, None);
        assert_eq!(store.load().await.expect("reload inf").sidebar_width, None);
    }

    #[test]
    fn validate_window_bounds_rejects_offscreen_and_undersized_and_nan() {
        let primary = WorkArea {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
        };
        let areas = [primary];

        // Off-screen (disconnected secondary monitor).
        let offscreen = WindowBounds {
            x: 2400.0,
            y: 100.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&offscreen, &areas, 920.0, 620.0),
            None
        );

        // Barely peeking (below visible threshold).
        let sliver = WindowBounds {
            x: 1910.0,
            y: 100.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(validate_window_bounds(&sliver, &areas, 920.0, 620.0), None);

        // Undersized.
        let small = WindowBounds {
            x: 100.0,
            y: 100.0,
            width: 600.0,
            height: 700.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(validate_window_bounds(&small, &areas, 920.0, 620.0), None);

        // Non-finite.
        let nan_bounds = WindowBounds {
            x: f32::NAN,
            y: 100.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&nan_bounds, &areas, 920.0, 620.0),
            None
        );

        let inf_bounds = WindowBounds {
            x: 100.0,
            y: 100.0,
            width: f32::INFINITY,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&inf_bounds, &areas, 920.0, 620.0),
            None
        );

        // No displays.
        let valid = WindowBounds {
            x: 100.0,
            y: 100.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(validate_window_bounds(&valid, &[], 920.0, 620.0), None);
    }

    #[test]
    fn validate_window_bounds_accepts_and_clamps_partially_clipped_window() {
        let primary = WorkArea {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
        };
        let left_monitor = WorkArea {
            x: -1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
        };

        // Clipped past right/bottom edges of primary monitor.
        let clipped = WindowBounds {
            x: 1400.0,
            y: 600.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&clipped, &[primary], 920.0, 620.0),
            Some(WindowBounds {
                x: 760.0,
                y: 280.0,
                width: 1160.0,
                height: 760.0,
                maximized: false,
                normal_rect: None,
            })
        );

        // Oversized window moved onto a smaller screen clamps width/height and preserves maximized.
        let laptop = WorkArea {
            x: 0.0,
            y: 0.0,
            width: 1366.0,
            height: 728.0,
        };
        let oversized = WindowBounds {
            x: -50.0,
            y: -20.0,
            width: 1600.0,
            height: 900.0,
            maximized: true,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&oversized, &[laptop], 920.0, 620.0),
            Some(WindowBounds {
                x: 0.0,
                y: 0.0,
                width: 1366.0,
                height: 728.0,
                maximized: true,
                normal_rect: None,
            })
        );

        // Secondary monitor with negative coordinates.
        let on_left = WindowBounds {
            x: -1600.0,
            y: 120.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
            normal_rect: None,
        };
        assert_eq!(
            validate_window_bounds(&on_left, &[primary, left_monitor], 920.0, 620.0),
            Some(on_left)
        );
    }

    #[tokio::test]
    async fn config_without_updater_fields_defaults_to_enabled_and_undismissed() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            "schema_version = 1\ntheme = \"dark\"\nanimations = true\n",
        )
        .expect("write legacy config");

        let cfg = store.load().await.expect("load legacy config");
        assert!(cfg.auto_check_updates);
        assert!(cfg.auto_download_updates);
        assert!(cfg.show_whats_new);
        assert_eq!(cfg.dismissed_update_version, None);
    }

    #[tokio::test]
    async fn config_round_trips_updater_preferences_and_omits_none_dismissed() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        let updated = store
            .update(ConfigPatch {
                auto_check_updates: Some(false),
                auto_download_updates: Some(false),
                show_whats_new: Some(false),
                dismissed_update_version: Some(Some(" 0.2.0 ".into())),
                ..ConfigPatch::default()
            })
            .await
            .expect("update preferences");

        assert!(!updated.auto_check_updates);
        assert!(!updated.auto_download_updates);
        assert!(!updated.show_whats_new);
        assert_eq!(updated.dismissed_update_version.as_deref(), Some("0.2.0"));

        let reloaded = store.load().await.expect("reload updated");
        assert_eq!(reloaded, updated);

        // Blank string trims to None and omits dismissed_update_version from TOML.
        let cleared = store
            .update(ConfigPatch {
                dismissed_update_version: Some(Some("   ".into())),
                ..ConfigPatch::default()
            })
            .await
            .expect("clear via blank");
        assert_eq!(cleared.dismissed_update_version, None);

        let raw = fs::read_to_string(store.config_path()).expect("read config.toml");
        assert!(
            !raw.contains("dismissed_update_version"),
            "expected None dismissed_update_version to be omitted from config.toml, got:\n{raw}"
        );

        // Explicit Some(None) clears a previously set value.
        store
            .update(ConfigPatch {
                dismissed_update_version: Some(Some("0.3.0".into())),
                ..ConfigPatch::default()
            })
            .await
            .expect("set version");
        let cleared_explicit = store
            .update(ConfigPatch {
                dismissed_update_version: Some(None),
                ..ConfigPatch::default()
            })
            .await
            .expect("clear explicit");
        assert_eq!(cleared_explicit.dismissed_update_version, None);
    }

    #[test]
    fn window_bounds_normal_rect_round_trips_and_omits_when_none() {
        let legacy_toml = "[window_bounds]\nx = 100.0\ny = 80.0\nwidth = 1160.0\nheight = 760.0\nmaximized = true\n";
        let parsed: Config = toml::from_str(legacy_toml).expect("parse legacy toml");
        let wb = parsed.window_bounds.expect("bounds");
        assert_eq!(wb.normal_rect, None);

        let encoded_none = toml::to_string(&parsed).expect("serialize none");
        assert!(!encoded_none.contains("normal_rect"));

        let legacy_json = r#"{"window_bounds":{"x":100.0,"y":80.0,"width":1160.0,"height":760.0,"maximized":false}}"#;
        let from_json: Config = serde_json::from_str(legacy_json).expect("parse legacy json");
        assert_eq!(
            from_json.window_bounds.expect("json bounds").normal_rect,
            None
        );

        let rect = PhysicalRect {
            left: 120,
            top: 90,
            right: 1860,
            bottom: 1230,
        };
        let mut with_rect = parsed.clone();
        with_rect.window_bounds = Some(WindowBounds {
            normal_rect: Some(rect),
            ..wb
        });
        let encoded_some = toml::to_string(&with_rect).expect("serialize some");
        assert!(encoded_some.contains("normal_rect"));
        let round_tripped: Config = toml::from_str(&encoded_some).expect("reparse");
        assert_eq!(round_tripped.window_bounds.unwrap().normal_rect, Some(rect));
    }

    #[test]
    fn validate_physical_rect_rejects_disconnected_and_degenerate_accepts_workspace_offset() {
        let primary = PhysicalRect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1400,
        };
        let left_shifted = PhysicalRect {
            left: -1920,
            top: -40,
            right: 0,
            bottom: 1000,
        };
        assert!(
            validate_physical_rect(
                PhysicalRect {
                    left: 100,
                    top: 100,
                    right: 1300,
                    bottom: 900,
                },
                &[primary],
                920,
                620,
            )
            .is_some()
        );
        assert!(
            validate_physical_rect(
                PhysicalRect {
                    left: -1600,
                    top: 20,
                    right: -400,
                    bottom: 820,
                },
                &[primary, left_shifted],
                920,
                620,
            )
            .is_some()
        );
        // Disconnected right monitor.
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: 2600,
                    top: 100,
                    right: 3800,
                    bottom: 900,
                },
                &[primary],
                920,
                620,
            ),
            None
        );
        // Sliver below 80px overlap.
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: 2500,
                    top: 100,
                    right: 3700,
                    bottom: 900,
                },
                &[primary],
                920,
                620,
            ),
            None
        );
        // Inverted, undersized, overflow, empty work areas.
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: 500,
                    top: 100,
                    right: 400,
                    bottom: 900,
                },
                &[primary],
                920,
                620,
            ),
            None
        );
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: 0,
                    top: 0,
                    right: 600,
                    bottom: 700,
                },
                &[primary],
                920,
                620,
            ),
            None
        );
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: i32::MIN,
                    top: 0,
                    right: 1000,
                    bottom: 900,
                },
                &[primary],
                920,
                620,
            ),
            None
        );
        assert_eq!(
            validate_physical_rect(
                PhysicalRect {
                    left: 100,
                    top: 100,
                    right: 1300,
                    bottom: 900,
                },
                &[],
                920,
                620,
            ),
            None
        );
    }

    #[test]
    fn validate_physical_rect_clamps_offscreen_title_bar_into_work_area() {
        let wa = PhysicalRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let offscreen_top = PhysicalRect {
            left: -1000,
            top: -600,
            right: 160,
            bottom: 160,
        };
        let clamped = validate_physical_rect(offscreen_top, &[wa], 920, 620)
            .expect("partially visible rect should clamp into work area");
        assert!(
            clamped.top >= wa.top,
            "top={} < wa.top={}",
            clamped.top,
            wa.top
        );
        assert!(
            clamped.top <= wa.bottom - 80,
            "top={} leaves title bar off bottom",
            clamped.top
        );
        assert_eq!(clamped.right - clamped.left, 1160);
        assert_eq!(clamped.bottom - clamped.top, 760);
        let horiz_overlap = clamped.right.min(wa.right) - clamped.left.max(wa.left);
        assert!(horiz_overlap >= 80, "horiz_overlap={horiz_overlap}");
    }

    #[tokio::test]
    async fn config_without_sort_fields_defaults_to_default_asc() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());
        fs::write(
            store.config_path(),
            "schema_version = 1\ntheme = \"dark\"\nanimations = true\n",
        )
        .expect("write legacy config");

        let cfg = store.load().await.expect("load legacy config");
        assert_eq!(cfg.schema_version, CONFIG_SCHEMA_VERSION);
        assert_eq!(cfg.mod_sort, ModSort::Default);
        assert_eq!(cfg.mod_sort_dir, ModSortDir::Asc);
    }

    #[tokio::test]
    async fn config_round_trips_mod_sort_and_dir_via_update() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        for (sort, dir_val, expected_sort_str, expected_dir_str) in [
            (ModSort::Default, ModSortDir::Asc, "default", "asc"),
            (ModSort::Name, ModSortDir::Desc, "name", "desc"),
            (ModSort::Status, ModSortDir::Asc, "status", "asc"),
            (ModSort::Size, ModSortDir::Desc, "size", "desc"),
        ] {
            let updated = store
                .update(ConfigPatch {
                    mod_sort: Some(sort),
                    mod_sort_dir: Some(dir_val),
                    ..ConfigPatch::default()
                })
                .await
                .expect("update mod sort");
            assert_eq!(updated.mod_sort, sort);
            assert_eq!(updated.mod_sort_dir, dir_val);

            let raw = fs::read_to_string(store.config_path()).expect("read config.toml");
            assert!(
                raw.contains(&format!("mod_sort = \"{expected_sort_str}\"")),
                "expected snake_case mod_sort in:\n{raw}"
            );
            assert!(
                raw.contains(&format!("mod_sort_dir = \"{expected_dir_str}\"")),
                "expected snake_case mod_sort_dir in:\n{raw}"
            );

            let reloaded = store.load().await.expect("reload config");
            assert_eq!(reloaded.mod_sort, sort);
            assert_eq!(reloaded.mod_sort_dir, dir_val);
        }
    }

    #[tokio::test]
    async fn config_game_launch_options_roundtrip_and_default_pruning() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::new(dir.path().to_path_buf());

        let mut patch_map = BTreeMap::new();
        patch_map.insert(
            "ror2".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Direct,
                args: "  --windowed -popupwindow  ".to_string(),
            }),
        );
        patch_map.insert(
            "gtfo".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Steam,
                args: String::new(),
            }),
        );
        patch_map.insert(
            "default-pruned".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Auto,
                args: "   ".to_string(),
            }),
        );

        let updated = store
            .update(ConfigPatch {
                game_launch_options: Some(patch_map),
                ..ConfigPatch::default()
            })
            .await
            .expect("update launch options");
        assert_eq!(updated.schema_version, CONFIG_SCHEMA_VERSION);
        assert_eq!(
            updated.game_launch_options.get("ror2"),
            Some(&GameLaunchOptions {
                mode: LaunchMode::Direct,
                args: "--windowed -popupwindow".to_string(),
            })
        );
        assert_eq!(
            updated.game_launch_options.get("gtfo"),
            Some(&GameLaunchOptions {
                mode: LaunchMode::Steam,
                args: String::new(),
            })
        );
        assert!(
            !updated.game_launch_options.contains_key("default-pruned"),
            "default (Auto, empty) entry must be pruned"
        );

        let raw = fs::read_to_string(store.config_path()).expect("read config.toml");
        assert!(raw.contains("mode = \"direct\""), "got:\n{raw}");
        assert!(raw.contains("mode = \"steam\""), "got:\n{raw}");

        let reloaded = store.load().await.expect("reload");
        assert_eq!(reloaded.game_launch_options, updated.game_launch_options);

        // Resetting an entry back to default (Auto, "") removes it from config.toml.
        let mut reset_map = BTreeMap::new();
        reset_map.insert(
            "ror2".to_string(),
            Some(GameLaunchOptions {
                mode: LaunchMode::Auto,
                args: String::new(),
            }),
        );
        reset_map.insert("gtfo".to_string(), None);
        let cleared = store
            .update(ConfigPatch {
                game_launch_options: Some(reset_map),
                ..ConfigPatch::default()
            })
            .await
            .expect("clear launch options");
        assert!(cleared.game_launch_options.is_empty());
    }
}
