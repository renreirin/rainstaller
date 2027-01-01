use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use rainstaller_core::{APP_VERSION, CatalogSource, DEFAULT_CATALOG_URL, ModStatus};

use crate::{
    motion, platform_win,
    state::AppModel,
    theme::{BackdropMode, ThemePreference},
};

pub const MAX_ERROR_LOG_BYTES: usize = 4096;
const MAX_ID_CHARS: usize = 64;
const MAX_OS_CHARS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogSourceKind {
    Default,
    Custom,
}

impl CatalogSourceKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogLoadStatus {
    Remote,
    Cache,
    Loading,
    Error,
    Empty,
}

impl CatalogLoadStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Remote => "remote",
            Self::Cache => "cache",
            Self::Loading => "loading",
            Self::Error => "error",
            Self::Empty => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastErrorLogStatus {
    Present,
    None,
}

impl LastErrorLogStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameDiagnosticRow {
    pub game_id: String,
    pub installed: usize,
    pub enabled: usize,
    pub outdated: usize,
    pub drifted: usize,
}

/// Strictly allowlisted diagnostics summary (never holds paths, usernames, hostnames,
/// custom catalog URLs, or `last-error.log` contents).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticSnapshot {
    pub app_version: String,
    pub os: String,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub scale_percent: u32,
    pub display_count: usize,
    pub configured_theme: &'static str,
    pub effective_theme: &'static str,
    pub configured_backdrop: &'static str,
    pub effective_backdrop: &'static str,
    pub reduced_motion: bool,
    pub catalog_source_kind: CatalogSourceKind,
    pub catalog_status: CatalogLoadStatus,
    pub catalog_schema_version: Option<u32>,
    pub catalog_game_count: usize,
    pub catalog_mod_count: usize,
    pub configured_game_count: usize,
    pub games: Vec<GameDiagnosticRow>,
    pub last_error_log: LastErrorLogStatus,
}

pub fn last_error_log_path() -> Option<PathBuf> {
    rainstaller_core::local_data_dir().map(|d| d.join("last-error.log"))
}

pub fn last_error_log_status() -> LastErrorLogStatus {
    if last_error_log_path().is_some_and(|p| p.is_file()) {
        LastErrorLogStatus::Present
    } else {
        LastErrorLogStatus::None
    }
}

/// Strip control characters and backticks, trim whitespace, and cap to `max_chars` scalars.
pub fn sanitize_field(value: &str, max_chars: usize) -> String {
    value
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '`')
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn theme_token(pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::System => "system",
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    }
}

fn backdrop_token(mode: BackdropMode) -> &'static str {
    match mode {
        BackdropMode::Mica => "mica",
        BackdropMode::MicaAlt => "mica_alt",
        BackdropMode::Solid => "solid",
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_diagnostic_snapshot(
    app: &AppModel,
    system_is_dark: bool,
    viewport_width: u32,
    viewport_height: u32,
    scale_percent: u32,
    display_count: usize,
    os: String,
    last_error_log: LastErrorLogStatus,
) -> DiagnosticSnapshot {
    let effective_theme = if app.theme_pref.resolve_dark(system_is_dark) {
        "dark"
    } else {
        "light"
    };
    let catalog_source_kind = if app.config.catalog_url == DEFAULT_CATALOG_URL {
        CatalogSourceKind::Default
    } else {
        CatalogSourceKind::Custom
    };
    let catalog_status = if app.catalog_loading {
        CatalogLoadStatus::Loading
    } else if app.catalog_error.is_some() {
        CatalogLoadStatus::Error
    } else {
        match app.catalog_source {
            CatalogSource::Remote => CatalogLoadStatus::Remote,
            CatalogSource::Cache => CatalogLoadStatus::Cache,
            CatalogSource::None => CatalogLoadStatus::Empty,
        }
    };
    let catalog_schema_version = app.catalog().map(|c| c.schema_version);
    let catalog_game_count = app
        .catalog_meta
        .as_ref()
        .map(|m| m.game_count)
        .unwrap_or_else(|| app.catalog().map_or(0, |c| c.games.len()));
    let catalog_mod_count = app
        .catalog_meta
        .as_ref()
        .map(|m| m.mod_count)
        .unwrap_or_else(|| app.catalog().map_or(0, |c| c.mods.len()));

    let configured_game_count = app
        .game_folders
        .values()
        .filter(|info| info.active_path().is_some())
        .count();

    let mut game_ids: BTreeSet<String> = BTreeSet::new();
    for g in app.games() {
        game_ids.insert(g.id.clone());
    }
    for gid in app.game_folders.keys() {
        game_ids.insert(gid.clone());
    }
    for gid in app.game_state_ids() {
        game_ids.insert(gid.to_string());
    }

    let games = game_ids
        .into_iter()
        .map(|game_id| {
            let counts = app.counts_for_game(&game_id);
            let drifted = app.game_state(&game_id).map_or(0, |gs| {
                gs.mods
                    .values()
                    .filter(|m| m.status != ModStatus::Ok)
                    .count()
            });
            GameDiagnosticRow {
                game_id,
                installed: counts.installed,
                enabled: counts.enabled,
                outdated: counts.updates,
                drifted,
            }
        })
        .collect();

    DiagnosticSnapshot {
        app_version: APP_VERSION.to_string(),
        os,
        viewport_width,
        viewport_height,
        scale_percent,
        display_count,
        configured_theme: theme_token(app.theme_pref),
        effective_theme,
        configured_backdrop: backdrop_token(app.requested_backdrop),
        effective_backdrop: backdrop_token(app.effective_backdrop),
        reduced_motion: motion::effective_reduce_motion(
            app.animations_enabled,
            app.system_prefers_reduced_motion,
        ),
        catalog_source_kind,
        catalog_status,
        catalog_schema_version,
        catalog_game_count,
        catalog_mod_count,
        configured_game_count,
        games,
        last_error_log,
    }
}

pub fn format_diagnostics(snapshot: &DiagnosticSnapshot) -> String {
    let app_ver = sanitize_field(&snapshot.app_version, MAX_ID_CHARS);
    let os = sanitize_field(&snapshot.os, MAX_OS_CHARS);
    let display_noun = if snapshot.display_count == 1 {
        "display"
    } else {
        "displays"
    };
    let reduced = if snapshot.reduced_motion { "on" } else { "off" };
    let schema = match snapshot.catalog_schema_version {
        Some(v) => format!("v{v}"),
        None => "none".to_string(),
    };

    let mut out = String::with_capacity(512);
    out.push_str("```text\n");
    let _ = writeln!(out, "app: Rainstaller v{app_ver}");
    let _ = writeln!(out, "os: {os}");
    let _ = writeln!(
        out,
        "display: {}x{} @ {}% ({} {display_noun})",
        snapshot.viewport_width,
        snapshot.viewport_height,
        snapshot.scale_percent,
        snapshot.display_count
    );
    let _ = writeln!(
        out,
        "appearance: theme={} ({}), backdrop={} ({}), reduced_motion={reduced}",
        snapshot.configured_theme,
        snapshot.effective_theme,
        snapshot.configured_backdrop,
        snapshot.effective_backdrop,
    );
    let _ = writeln!(
        out,
        "catalog: source={}, status={}, schema={schema}, games={}, mods={}",
        snapshot.catalog_source_kind.as_str(),
        snapshot.catalog_status.as_str(),
        snapshot.catalog_game_count,
        snapshot.catalog_mod_count,
    );
    let _ = writeln!(
        out,
        "library: configured_games={}",
        snapshot.configured_game_count
    );
    for row in &snapshot.games {
        let gid = sanitize_field(&row.game_id, MAX_ID_CHARS);
        let _ = writeln!(
            out,
            "  {gid}: installed={}, enabled={}, outdated={}, drifted={}",
            row.installed, row.enabled, row.outdated, row.drifted
        );
    }
    let _ = writeln!(out, "last_error_log: {}", snapshot.last_error_log.as_str());
    out.push_str("```");
    out
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or("")
}

pub fn format_last_error_entry(
    unix_secs: u64,
    app_version: &str,
    kind: &str,
    detail: &str,
) -> String {
    let ts = format_utc_timestamp(unix_secs);
    let raw = format!(
        "timestamp: {ts}\napp: Rainstaller v{app_version}\nkind: {kind}\ndetail: {detail}\n"
    );
    truncate_utf8_bytes(&raw, MAX_ERROR_LOG_BYTES).to_string()
}

static ERROR_LOG_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn write_last_error_log(path: &Path, kind: &str, detail: &str) -> bool {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent
        && fs::create_dir_all(dir).is_err()
    {
        return false;
    }
    let dir = parent.unwrap_or_else(|| Path::new("."));
    let seq = ERROR_LOG_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("last-error.{}.{seq}.tmp", std::process::id()));
    let entry = format_last_error_entry(current_unix_secs(), APP_VERSION, kind, detail);
    if fs::write(&tmp_path, entry.as_bytes()).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    true
}

fn write_default_last_error_log(kind: &str, detail: &str) -> Option<PathBuf> {
    let path = last_error_log_path()?;
    write_last_error_log(&path, kind, detail).then_some(path)
}

/// Install a process-wide panic hook (safe under `panic = "abort"`) that records
/// `last-error.log` best-effort and displays a native error dialog.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "non-string panic payload"
        };
        let detail = match info.location() {
            Some(loc) => format!(
                "{payload} (at {}:{}:{})",
                loc.file(),
                loc.line(),
                loc.column()
            ),
            None => payload.to_string(),
        };
        let log_hint = match write_default_last_error_log("panic", &detail) {
            Some(path) => format!("\n\nDetails were saved to:\n{}", path.display()),
            None => String::new(),
        };
        let summary = truncate_utf8_bytes(&detail, 512);
        let msg = format!(
            "Rainstaller encountered an unexpected error and must close.\n\n{summary}{log_hint}"
        );
        platform_win::show_error_message_box("Rainstaller — Unexpected Error", &msg);
    }));
}

/// Record a fatal startup error to `last-error.log` and display a native error dialog.
pub fn report_fatal_startup_error(stage: &str, err_text: &str) {
    let detail = format!("{stage}: {err_text}");
    let log_hint = match write_default_last_error_log("startup-error", &detail) {
        Some(path) => format!("\n\nDetails were saved to:\n{}", path.display()),
        None => String::new(),
    };
    let summary = truncate_utf8_bytes(&detail, 512);
    let msg = format!("Rainstaller could not start.\n\n{summary}{log_hint}");
    platform_win::show_error_message_box("Rainstaller — Startup Error", &msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_utc_timestamp_handles_epoch_and_known_dates() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_709_164_799), "2024-02-28T23:59:59Z");
        assert_eq!(format_utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn write_last_error_log_overwrites_caps_utf8_safely_and_handles_missing_parent() {
        let dir =
            std::env::temp_dir().join(format!("rainstaller-diag-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("last-error.log");

        assert!(write_last_error_log(
            &path,
            "startup-error",
            "first failure"
        ));
        let first = std::fs::read_to_string(&path).expect("read first");
        assert!(first.contains("first failure"));
        assert!(first.contains(rainstaller_core::APP_VERSION));

        let huge = "あ".repeat(3000);
        assert!(write_last_error_log(&path, "panic", &huge));
        let second = std::fs::read_to_string(&path).expect("read second valid utf8");
        assert!(second.len() <= MAX_ERROR_LOG_BYTES);
        assert!(!second.contains("first failure"));
        assert!(second.contains("kind: panic"));

        let leftover_tmps: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .expect("read parent")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "leftover .tmp files: {leftover_tmps:?}"
        );

        // Atomic rename onto an existing directory fails cleanly and leaves no .tmp file.
        let blocked = dir.join("blocked-dir");
        std::fs::create_dir_all(&blocked).expect("create blocking dir");
        assert!(!write_last_error_log(
            &blocked,
            "panic",
            "cannot replace dir"
        ));
        let blocked_tmps: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            blocked_tmps.is_empty(),
            "leftover .tmp after failed rename: {blocked_tmps:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_field_strips_control_chars_backticks_and_caps_length() {
        assert_eq!(sanitize_field("  ror2\r\n`rm -rf`\t\0 ", 64), "ror2rm -rf");
        assert_eq!(sanitize_field("abcdefghij", 5), "abcde");
        assert_eq!(sanitize_field("```text\nspoof", 32), "textspoof");
    }

    #[test]
    fn format_diagnostics_sanitizes_control_chars_backticks_and_leaks_zero_paths_or_urls() {
        let snap = DiagnosticSnapshot {
            app_version: "0.1.9".into(),
            os: "Windows 11 (build 26100.3476)".into(),
            viewport_width: 1160,
            viewport_height: 760,
            scale_percent: 150,
            display_count: 2,
            configured_theme: "system",
            effective_theme: "dark",
            configured_backdrop: "mica",
            effective_backdrop: "mica",
            reduced_motion: false,
            catalog_source_kind: CatalogSourceKind::Custom,
            catalog_status: CatalogLoadStatus::Remote,
            catalog_schema_version: Some(2),
            catalog_game_count: 2,
            catalog_mod_count: 48,
            configured_game_count: 1,
            games: vec![GameDiagnosticRow {
                game_id: "ror2\n```evil".into(),
                installed: 12,
                enabled: 10,
                outdated: 1,
                drifted: 2,
            }],
            last_error_log: LastErrorLogStatus::Present,
        };
        let out = format_diagnostics(&snap);
        assert!(out.starts_with("```text\n"));
        assert!(out.ends_with("\n```"));
        assert_eq!(out.matches("```").count(), 2);
        assert!(out.contains("app: Rainstaller v0.1.9"));
        assert!(out.contains("os: Windows 11 (build 26100.3476)"));
        assert!(out.contains("display: 1160x760 @ 150% (2 displays)"));
        assert!(
            out.contains(
                "appearance: theme=system (dark), backdrop=mica (mica), reduced_motion=off"
            )
        );
        assert!(out.contains("catalog: source=custom, status=remote, schema=v2, games=2, mods=48"));
        assert!(out.contains("library: configured_games=1"));
        assert!(out.contains("  ror2evil: installed=12, enabled=10, outdated=1, drifted=2"));
        assert!(out.contains("last_error_log: present"));
    }

    #[test]
    fn build_diagnostic_snapshot_excludes_paths_and_custom_urls_and_counts_outdated_and_drifted() {
        use rainstaller_core::{
            Catalog, CatalogSource, CoreEngine, Game, GameDetect, GameState, InstalledMod, Mod,
            ModDownload, ModInstall, ModStatus,
        };
        use std::collections::BTreeMap;

        let dir =
            std::env::temp_dir().join(format!("rainstaller-snap-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut app = crate::state::AppModel::new(engine);
        app.config.catalog_url = "https://private.example.invalid/secret-token/catalog.json".into();
        app.catalog_source = CatalogSource::Remote;
        app.game_folders.insert(
            "ror2".into(),
            crate::state::GameFolderInfo {
                override_path: Some(PathBuf::from(r"C:\Users\Alice\Games\RoR2")),
                detected: None,
                override_verified: true,
                config_dir: None,
            },
        );
        let mk_mod = |id: &str, ver: &str| Mod {
            id: id.into(),
            game_id: "ror2".into(),
            name: id.into(),
            summary: String::new(),
            description: None,
            author: None,
            version: ver.into(),
            role: None,
            tags: Vec::new(),
            min_app_version: None,
            requires: Vec::new(),
            conflicts: Vec::new(),
            recommends: Vec::new(),
            download: ModDownload {
                urls: vec!["https://dl.reir.in/m.zip".into()],
                filename: "m.zip".into(),
                sha256: "a".repeat(64),
                size_bytes: 10,
            },
            install: ModInstall {
                install_type: "extract".into(),
                target_dir: "BepInEx".into(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: Vec::new(),
                preserve_paths: Vec::new(),
            },
            requires_app_update: false,
            unsupported_strategy: false,
        };
        app.apply_catalog(Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "ror2".into(),
                name: "Risk of Rain 2".into(),
                detect: GameDetect {
                    steam_app_id: Some(632360),
                    steam_folder_name: None,
                    executable: "Risk of Rain 2.exe".into(),
                },
            }],
            mods: vec![
                mk_mod("m1", "1.0.0"),
                mk_mod("m2", "2.0.0"),
                mk_mod("m3", "1.0.0"),
            ],
        });
        let mk_inst = |id: &str, ver: &str, enabled: bool, status: ModStatus| InstalledMod {
            id: id.into(),
            game_id: "ror2".into(),
            name: id.into(),
            version: ver.into(),
            role: String::new(),
            enabled,
            status,
            requires: Vec::new(),
            conflicts: Vec::new(),
            installed_at: String::new(),
            updated_at: String::new(),
            files: Vec::new(),
        };
        let mut mods = BTreeMap::new();
        mods.insert("m1".into(), mk_inst("m1", "1.0.0", true, ModStatus::Ok));
        mods.insert("m2".into(), mk_inst("m2", "1.0.0", true, ModStatus::Ok));
        mods.insert(
            "m3".into(),
            mk_inst("m3", "1.0.0", false, ModStatus::Drifted),
        );
        app.set_game_state(
            "ror2".into(),
            GameState {
                deployed_root: Some(PathBuf::from(r"C:\Users\Alice\Games\RoR2")),
                mods,
                ..GameState::default()
            },
        );

        let snap = build_diagnostic_snapshot(
            &app,
            true,
            1280,
            800,
            125,
            1,
            "Windows 11 (build 26100.3476)".into(),
            LastErrorLogStatus::None,
        );
        let out = format_diagnostics(&snap);
        assert!(out.contains("source=custom"));
        assert!(out.contains("configured_games=1"));
        assert!(out.contains("  ror2: installed=3, enabled=2, outdated=1, drifted=1"));
        assert!(!out.contains("Alice"));
        assert!(!out.contains("secret-token"));
        assert!(!out.contains("private.example.invalid"));
        assert!(!out.contains("C:\\"));
        assert!(!out.contains("https://"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
