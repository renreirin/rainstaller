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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    #[default]
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub theme: Option<Theme>,
    pub animations: Option<bool>,
    pub catalog_url: Option<String>,
    pub game_folders: Option<BTreeMap<String, Option<PathBuf>>>,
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
}
