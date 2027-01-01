use super::*;
use rainstaller_core::{
    DownloadProgress, ExportLoadoutResult, GameDetect, Mod, ModDownload, ModInstall, UpdateInfo,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn test_engine() -> (CoreEngine, PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "rainstaller-ui-state-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let engine = CoreEngine::with_base_dir(dir.clone()).expect("core engine");
    (engine, dir)
}

fn catalog_mod(
    id: &str,
    name: &str,
    version: &str,
    role: Option<&str>,
    summary: &str,
    author: Option<&str>,
    tags: &[&str],
) -> Mod {
    Mod {
        id: id.into(),
        game_id: "gtfo".into(),
        name: name.into(),
        summary: summary.into(),
        description: None,
        author: author.map(Into::into),
        version: version.into(),
        role: role.map(Into::into),
        tags: tags.iter().map(|t| (*t).into()).collect(),
        min_app_version: None,
        requires: vec![],
        conflicts: vec![],
        recommends: vec![],
        download: ModDownload {
            urls: vec!["https://example.invalid/mod.zip".into()],
            filename: "mod.zip".into(),
            size_bytes: 2048,
            sha256: "a".repeat(64),
        },
        install: ModInstall {
            install_type: "archive".into(),
            target_dir: "BepInEx".into(),
            target_name: None,
            archive_root: None,
            strip_components: 0,
            exclude: vec![],
            preserve_paths: vec![],
        },
        unsupported_strategy: false,
        requires_app_update: false,
    }
}

fn installed_mod(
    id: &str,
    name: &str,
    version: &str,
    role: &str,
    enabled: bool,
    status: ModStatus,
) -> InstalledMod {
    InstalledMod {
        id: id.into(),
        game_id: "gtfo".into(),
        name: name.into(),
        version: version.into(),
        role: role.into(),
        enabled,
        status,
        requires: vec![],
        conflicts: vec![],
        installed_at: String::new(),
        updated_at: String::new(),
        files: vec![],
    }
}

fn sample_model() -> (AppModel, PathBuf) {
    let (engine, dir) = test_engine();
    let mut model = AppModel::new(engine);
    model.selected_game_id = Some("gtfo".into());
    model.catalog = Some(Catalog {
        schema_version: 2,
        catalog_id: "cat".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        }],
        mods: vec![
            catalog_mod(
                "z-plugin",
                "Zeta Plugin",
                "2.0.0",
                Some("plugin"),
                "Adds UI tweaks",
                Some("Alice"),
                &["hud"],
            ),
            catalog_mod(
                "a-lib",
                "AlphaLib",
                "1.0.0",
                Some("library"),
                "Shared helpers",
                Some("Bob"),
                &["core"],
            ),
            catalog_mod(
                "b-fw",
                "BepInExPack",
                "5.4.21",
                Some("framework"),
                "Loader",
                Some("BepInEx"),
                &["loader"],
            ),
            catalog_mod(
                "m-other",
                "Beta Mod",
                "1.2.0",
                None,
                "Gameplay tweak",
                None,
                &["coop"],
            ),
        ],
    });
    let mut gs = GameState::default();
    gs.mods.insert(
        "z-plugin".into(),
        installed_mod(
            "z-plugin",
            "Zeta Plugin",
            "1.5.0",
            "plugin",
            true,
            ModStatus::Ok,
        ),
    );
    gs.mods.insert(
        "b-fw".into(),
        installed_mod(
            "b-fw",
            "BepInExPack",
            "5.4.21",
            "framework",
            true,
            ModStatus::Drifted,
        ),
    );
    gs.mods.insert(
        "unlisted-x".into(),
        installed_mod(
            "unlisted-x",
            "Old Local Mod",
            "0.9.0",
            "",
            false,
            ModStatus::MissingPayload,
        ),
    );
    model.set_game_state("gtfo".into(), gs);
    (model, dir)
}

#[test]
fn merged_mods_merges_catalog_installed_and_unlisted_with_framework_first_sorting() {
    let (model, dir) = sample_model();
    let merged = model.merged_mods("gtfo");
    let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["b-fw", "a-lib", "m-other", "unlisted-x", "z-plugin"]
    );

    assert_eq!(merged[0].status, ModStatus::Drifted);
    assert!(!merged[0].has_update);

    let unlisted = &merged[3];
    assert!(unlisted.unlisted);
    assert_eq!(unlisted.status, ModStatus::MissingPayload);
    assert!(!unlisted.enabled);

    let zeta = &merged[4];
    assert!(zeta.has_update);
    assert_eq!(zeta.installed_version.as_deref(), Some("1.5.0"));
    assert_eq!(zeta.version, "2.0.0");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filtered_mods_respects_filter_and_case_insensitive_search() {
    let (mut model, dir) = sample_model();

    model.filter = ModFilter::Installed;
    let ids: Vec<_> = model
        .filtered_mods("gtfo")
        .iter()
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(ids, vec!["b-fw", "unlisted-x", "z-plugin"]);

    model.filter = ModFilter::Updates;
    let ids: Vec<_> = model
        .filtered_mods("gtfo")
        .iter()
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(ids, vec!["z-plugin"]);

    model.filter = ModFilter::All;
    model.search_query = "ALICE".into();
    assert_eq!(model.filtered_mods("gtfo").len(), 1);
    assert_eq!(model.filtered_mods("gtfo")[0].id, "z-plugin");

    model.search_query = "COOP".into();
    assert_eq!(model.filtered_mods("gtfo")[0].id, "m-other");

    model.search_query = "UNLISTED-X".into();
    assert_eq!(model.filtered_mods("gtfo")[0].id, "unlisted-x");

    model.search_query = "shared helpers".into();
    assert_eq!(model.filtered_mods("gtfo")[0].id, "a-lib");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn counts_for_game_computes_all_installed_enabled_and_updates() {
    let (model, dir) = sample_model();
    let counts = model.counts_for_game("gtfo");
    assert_eq!(
        counts,
        GameCounts {
            all: 5,
            installed: 3,
            enabled: 2,
            updates: 1,
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ops_model_tracks_progress_stage_cancellation_and_summary() {
    let mut ops = OpsModel::new();
    assert_eq!(ops.active_summary(), (0, None));
    assert!(!ops.cancel_local("missing"));

    let tok_a = ops.begin_op("gtfo".into(), "mod-a".into(), "downloading", "Starting");
    let _tok_b = ops.begin_op("gtfo".into(), "mod-b".into(), "installing", "Unpacking");
    assert!(ops.is_busy("mod-a"));
    assert_eq!(ops.active_summary(), (2, Some(0.0)));

    ops.apply_download_progress(DownloadProgress {
        mod_id: "mod-a".into(),
        bytes_downloaded: 50,
        total_bytes: 100,
        percent: 120.0,
        speed_bytes_per_sec: 1024.0,
        eta_seconds: 1.0,
    });
    assert_eq!(ops.op_for("mod-a").expect("op-a").percent, 100.0);
    assert!(ops.op_for("mod-a").expect("op-a").progress.is_some());

    ops.apply_mod_op(
        "gtfo".into(),
        "mod-b".into(),
        "verifying".into(),
        50.0,
        "Checking".into(),
    );
    assert_eq!(ops.active_summary(), (2, Some(75.0)));

    assert!(ops.cancel_local("mod-a"));
    assert!(tok_a.is_cancelled());

    ops.apply_mod_op(
        "gtfo".into(),
        "mod-a".into(),
        "done".into(),
        100.0,
        "Done".into(),
    );
    assert!(!ops.is_busy("mod-a"));
    assert_eq!(ops.active_summary(), (1, Some(50.0)));

    ops.finish_op("mod-b");
    ops.finish_op("mod-a");
    assert_eq!(ops.active_summary(), (0, None));
}

#[test]
fn ops_model_clears_transitive_deps_on_root_finish_and_ignores_late_events() {
    let mut ops = OpsModel::new();
    let _tok = ops.begin_op("gtfo".into(), "root-mod".into(), "installing", "Starting");

    // Transitive dependency emits download progress and stage updates without its own root op.
    ops.apply_download_progress(DownloadProgress {
        mod_id: "dep-lib".into(),
        bytes_downloaded: 25,
        total_bytes: 100,
        percent: 25.0,
        speed_bytes_per_sec: 100.0,
        eta_seconds: 1.0,
    });
    ops.apply_mod_op(
        "gtfo".into(),
        "dep-fw".into(),
        "extracting".into(),
        60.0,
        "Unpacking".into(),
    );
    assert!(ops.is_busy("dep-lib"));
    assert!(ops.is_busy("dep-fw"));

    // Finishing the root clears all transitive deps for that game (even if dep "done" lagged).
    ops.finish_op("root-mod");
    assert!(!ops.is_busy("root-mod"));
    assert!(!ops.is_busy("dep-lib"));
    assert!(!ops.is_busy("dep-fw"));
    assert_eq!(ops.active_summary(), (0, None));

    // Late non-terminal events after finish must not re-insert zombie ops.
    ops.apply_download_progress(DownloadProgress {
        mod_id: "dep-lib".into(),
        bytes_downloaded: 90,
        total_bytes: 100,
        percent: 90.0,
        speed_bytes_per_sec: 100.0,
        eta_seconds: 0.1,
    });
    ops.apply_mod_op(
        "gtfo".into(),
        "root-mod".into(),
        "verifying".into(),
        80.0,
        "Late event".into(),
    );
    assert_eq!(ops.active_summary(), (0, None));
    assert!(!ops.is_busy("dep-lib"));
    assert!(!ops.is_busy("root-mod"));
}

#[test]
fn ops_model_tracks_update_all_game_op_lifecycle_and_clamps_nan() {
    let mut ops = OpsModel::new();
    ops.begin_game_op("gtfo");

    ops.apply_mod_op(
        "gtfo".into(),
        "mod-1".into(),
        "updating".into(),
        f64::NAN,
        "Starting".into(),
    );
    assert_eq!(ops.op_for("mod-1").expect("mod-1").percent, 0.0);

    ops.apply_download_progress(DownloadProgress {
        mod_id: "mod-2".into(),
        bytes_downloaded: 0,
        total_bytes: 0,
        percent: f64::NAN,
        speed_bytes_per_sec: 0.0,
        eta_seconds: 0.0,
    });
    assert_eq!(ops.op_for("mod-2").expect("mod-2").percent, 0.0);
    assert_eq!(ops.active_summary(), (2, Some(0.0)));

    // Different game without an active root op is ignored.
    ops.apply_mod_op(
        "other-game".into(),
        "mod-x".into(),
        "updating".into(),
        50.0,
        "Ignored".into(),
    );
    assert!(!ops.is_busy("mod-x"));

    ops.finish_game_op("gtfo");
    assert_eq!(ops.active_summary(), (0, None));
    assert!(!ops.is_busy("mod-1"));
    assert!(!ops.is_busy("mod-2"));
}

#[test]
fn ops_model_op_for_game_scopes_to_game_id_or_empty() {
    let mut ops = OpsModel::new();
    let _tok = ops.begin_op("gtfo".into(), "shared-mod".into(), "installing", "Working");
    assert!(ops.op_for_game("gtfo", "shared-mod").is_some());
    assert!(ops.op_for_game("ror2", "shared-mod").is_none());

    // When multiple games have active ops, an unmatched download progress event has empty game_id.
    ops.begin_game_op("ror2");
    ops.apply_download_progress(DownloadProgress {
        mod_id: "ambiguous-dep".into(),
        bytes_downloaded: 10,
        total_bytes: 100,
        percent: 10.0,
        speed_bytes_per_sec: 10.0,
        eta_seconds: 9.0,
    });
    assert_eq!(
        ops.op_for("ambiguous-dep").expect("ambiguous-dep").game_id,
        ""
    );
    assert!(ops.op_for_game("gtfo", "ambiguous-dep").is_some());
    assert!(ops.op_for_game("ror2", "ambiguous-dep").is_some());

    ops.finish_op("shared-mod");
    ops.finish_game_op("ror2");
}

#[test]
fn formatting_helpers_produce_expected_strings() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(2048), "2.0 KB");
    assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(format_bytes(3 * 1024 * 1024 * 1024 / 2), "1.50 GB");

    assert_eq!(format_speed(0.0), "—");
    assert_eq!(format_speed(2048.0), "2.0 KB/s");

    assert_eq!(format_eta(-1.0), "—");
    assert_eq!(format_eta(42.0), "42s");
    assert_eq!(format_eta(125.0), "2m 05s");
    assert_eq!(format_eta(3665.0), "1h 01m");

    assert_eq!(format_version(""), "—");
    assert_eq!(format_version("1.2.3"), "v1.2.3");
    assert_eq!(format_version("v2.0.0"), "v2.0.0");

    assert_eq!(format_stage("downloading"), "Downloading");
    assert_eq!(format_stage("extracting"), "Extracting");
    assert_eq!(format_stage("done"), "Done");
    assert_eq!(format_stage(""), "Working");

    let short = Path::new(r"D:\Games\GTFO");
    assert_eq!(compact_path(short), r"D:\Games\GTFO");
    let long = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Risk of Rain 2");
    let compacted = compact_path(long);
    assert!(compacted.contains("..."));
    assert!(compacted.ends_with(r"common\Risk of Rain 2"));
}

#[test]
fn startup_view_defaults_to_home_and_stays_home_after_catalog_refresh() {
    let (engine, dir) = test_engine();
    let mut model = AppModel::new(engine);
    assert_eq!(model.active_view, WorkspaceView::Home);

    let cat1 = Catalog {
        schema_version: 2,
        catalog_id: "cat".into(),
        catalog_name: "Cat 1".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        }],
        mods: vec![],
    };
    model.apply_catalog(cat1.clone());
    assert_eq!(model.active_view, WorkspaceView::Home);
    assert_eq!(model.selected_game_id.as_deref(), Some("gtfo"));

    let mut cat2 = cat1;
    cat2.catalog_name = "Cat 2".into();
    model.apply_catalog(cat2);
    assert_eq!(model.active_view, WorkspaceView::Home);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ops_model_has_active_game_op_guards_play() {
    let (mut model, dir) = sample_model();
    let mut ops = OpsModel::new();

    assert!(!ops.has_active_game_op("gtfo"));
    assert!(!model.can_play_game("gtfo", &ops));

    model.game_folders.insert(
        "gtfo".into(),
        GameFolderInfo {
            override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
            detected: None,
            override_verified: true,
            config_dir: None,
        },
    );
    assert!(model.can_play_game("gtfo", &ops));

    let _tok = ops.begin_op("gtfo".into(), "mod-a".into(), "installing", "Working");
    assert!(ops.has_active_game_op("gtfo"));
    assert!(!model.can_play_game("gtfo", &ops));
    ops.finish_op("mod-a");
    assert!(!ops.has_active_game_op("gtfo"));
    assert!(model.can_play_game("gtfo", &ops));

    ops.begin_game_op("gtfo");
    assert!(ops.has_active_game_op("gtfo"));
    assert!(!model.can_play_game("gtfo", &ops));
    ops.finish_game_op("gtfo");
    assert!(model.can_play_game("gtfo", &ops));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn select_game_resets_search_query_and_filter_to_all() {
    let (mut model, dir) = sample_model();
    model.search_query = "zeta".into();
    model.filter = ModFilter::Installed;
    model.selected_mod_id = Some("z-plugin".into());
    model.inspector_open = true;

    let changed = model.select_game("ror2", ModFilter::All);
    assert!(changed);
    assert_eq!(model.active_view, WorkspaceView::Game);
    assert_eq!(model.selected_game_id.as_deref(), Some("ror2"));
    assert_eq!(model.filter, ModFilter::All);
    assert!(model.search_query.is_empty());
    assert!(model.selected_mod_id.is_none());
    assert!(!model.inspector_open);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn select_game_with_updates_filter_lands_on_updates() {
    let (mut model, dir) = sample_model();
    model.search_query = "stale".into();
    model.filter = ModFilter::Installed;

    let changed = model.select_game("gtfo", ModFilter::Updates);
    assert!(!changed);
    assert_eq!(model.active_view, WorkspaceView::Game);
    assert_eq!(model.filter, ModFilter::Updates);
    assert!(model.search_query.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn can_play_game_returns_false_while_launching_and_recovers_on_finish() {
    let (mut model, dir) = sample_model();
    let mut ops = OpsModel::new();
    model.game_folders.insert(
        "gtfo".into(),
        GameFolderInfo {
            override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
            detected: None,
            override_verified: true,
            config_dir: None,
        },
    );
    assert!(model.can_play_game("gtfo", &ops));
    assert!(!ops.is_launching("gtfo"));

    ops.start_launching("gtfo");
    assert!(ops.is_launching("gtfo"));
    assert!(!model.can_play_game("gtfo", &ops));

    ops.finish_launching("gtfo");
    assert!(!ops.is_launching("gtfo"));
    assert!(model.can_play_game("gtfo", &ops));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ops_model_is_game_locked_covers_ops_update_all_and_launch() {
    let mut ops = OpsModel::new();
    assert!(!ops.is_game_locked("gtfo"));
    assert!(!ops.is_game_locked("ror2"));

    let _tok = ops.begin_op("gtfo".into(), "m1".into(), "downloading", "Working");
    assert!(ops.is_game_locked("gtfo"));
    assert!(!ops.is_game_locked("ror2"));
    ops.finish_op("m1");
    assert!(!ops.is_game_locked("gtfo"));

    ops.begin_game_op("gtfo");
    assert!(ops.is_game_locked("gtfo"));
    assert!(!ops.is_game_locked("ror2"));
    ops.finish_game_op("gtfo");
    assert!(!ops.is_game_locked("gtfo"));

    let _ua = ops.begin_update_all("gtfo");
    assert!(ops.is_game_locked("gtfo"));
    assert!(!ops.is_game_locked("ror2"));
    ops.finish_update_all("gtfo");
    assert!(!ops.is_game_locked("gtfo"));

    ops.start_launching("gtfo");
    assert!(ops.is_game_locked("gtfo"));
    assert!(!ops.is_game_locked("ror2"));
    ops.finish_launching("gtfo");
    assert!(!ops.is_game_locked("gtfo"));
}

#[test]
fn ops_model_update_all_cancel_state_is_game_scoped() {
    let mut ops = OpsModel::new();
    let tok = ops.begin_update_all("gtfo");
    assert!(ops.is_updating_all("gtfo"));
    assert!(!ops.is_updating_all("ror2"));
    assert!(!ops.is_cancelling_update_all("gtfo"));
    assert!(!ops.cancel_update_all("ror2"));

    assert!(ops.cancel_update_all("gtfo"));
    assert!(tok.is_cancelled());
    assert!(ops.is_cancelling_update_all("gtfo"));
    assert!(!ops.is_cancelling_update_all("ror2"));

    ops.finish_update_all("gtfo");
    assert!(!ops.is_updating_all("gtfo"));
    assert!(!ops.is_cancelling_update_all("gtfo"));
    assert!(!ops.is_game_locked("gtfo"));
}

#[test]
fn app_model_clear_verify_results_for_game_only_clears_target_game() {
    let (mut model, dir) = sample_model();
    let ok_res = VerifyResult {
        ok: true,
        missing: vec![],
        corrupted: vec![],
        modified_configs: vec![],
        missing_payload: false,
    };
    model
        .verify_results
        .insert(AppModel::verify_result_key("gtfo", "m1"), ok_res.clone());
    model
        .verify_results
        .insert(AppModel::verify_result_key("gtfo", "m2"), ok_res.clone());
    model
        .verify_results
        .insert(AppModel::verify_result_key("ror2", "m1"), ok_res);

    assert!(model.clear_verify_results_for_game("gtfo"));
    assert!(model.verify_result("gtfo", "m1").is_none());
    assert!(model.verify_result("gtfo", "m2").is_none());
    assert!(model.verify_result("ror2", "m1").is_some());
    assert!(!model.clear_verify_results_for_game("gtfo"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vanilla_snapshot_count_tracks_installed_snapshot_entries() {
    let (mut model, dir) = sample_model();
    assert_eq!(model.vanilla_snapshot_count("gtfo"), 0);

    let gs = model.game_state_mut("gtfo").expect("gtfo state");
    for m in gs.mods.values_mut() {
        m.enabled = false;
    }
    gs.vanilla_snapshot = vec![
        "z-plugin".into(),
        "z-plugin".into(),
        "b-fw".into(),
        "uninstalled-ghost".into(),
    ];
    assert_eq!(model.vanilla_snapshot_count("gtfo"), 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn slash_shortcut_only_triggers_in_game_view_and_not_in_modal() {
    let (model, dir) = sample_model();
    let games = model.games();

    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Game,
            false,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        Some(GlobalShortcutAction::FocusSearch)
    );
    // No-op on Home or Settings.
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Home,
            false,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Settings,
            false,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        None
    );
    // No-op when search input focused or dialog open.
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Game,
            true,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Game,
            false,
            true,
            games,
            Some("gtfo"),
            false,
        ),
        None
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_menu_blocks_global_shortcuts_and_mod_row_keys() {
    let (model, dir) = sample_model();
    let games = model.games();
    let menu_blocking = true;

    for input in [
        GlobalShortcutInput::SlashSearch,
        GlobalShortcutInput::CtrlZero,
        GlobalShortcutInput::CtrlDigit(1),
        GlobalShortcutInput::PlayGame,
    ] {
        assert_eq!(
            resolve_global_shortcut(
                input,
                WorkspaceView::Game,
                false,
                menu_blocking,
                games,
                Some("gtfo"),
                true,
            ),
            None
        );
    }

    assert!(mod_row_keys_blocked(menu_blocking, false, false));
    let visible = vec!["mod-a".to_string(), "mod-b".to_string()];
    for input in [
        ModRowKeyInput::Up,
        ModRowKeyInput::Down,
        ModRowKeyInput::Space,
        ModRowKeyInput::Enter,
    ] {
        assert_eq!(
            resolve_mod_row_key(
                input,
                WorkspaceView::Game,
                false,
                mod_row_keys_blocked(menu_blocking, false, false),
                true,
                &visible,
                Some("mod-a"),
            ),
            None
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_0_opens_home_and_ctrl_digits_ignore_out_of_range() {
    let (model, dir) = sample_model();
    let games = model.games(); // 1 game: "gtfo"

    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::CtrlZero,
            WorkspaceView::Game,
            false,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        Some(GlobalShortcutAction::OpenHome)
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::CtrlZero,
            WorkspaceView::Game,
            false,
            true,
            games,
            Some("gtfo"),
            false,
        ),
        None
    );

    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::CtrlDigit(1),
            WorkspaceView::Home,
            false,
            false,
            games,
            None,
            false,
        ),
        Some(GlobalShortcutAction::SelectGame("gtfo".into()))
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::CtrlDigit(2),
            WorkspaceView::Home,
            false,
            false,
            games,
            None,
            false,
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::CtrlDigit(0),
            WorkspaceView::Home,
            false,
            false,
            games,
            None,
            false,
        ),
        None
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn f5_only_plays_in_game_view_when_can_play_game() {
    let (mut model, dir) = sample_model();
    let mut ops = OpsModel::new();
    let games = model.games().to_vec();

    // Unverified folder -> can_play_game is false -> F5 no-op.
    assert!(!model.can_play_game("gtfo", &ops));
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            false,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        None
    );

    // Verified folder -> plays in Game view, ignored on Home/Settings or in modal.
    model.game_folders.insert(
        "gtfo".into(),
        GameFolderInfo {
            override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
            detected: None,
            override_verified: true,
            config_dir: None,
        },
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            false,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        Some(GlobalShortcutAction::PlayGame("gtfo".into()))
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Home,
            false,
            false,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Settings,
            false,
            false,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            true,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        None
    );

    // Launch cooldown -> can_play_game is false -> F5 no-op.
    ops.start_launching("gtfo");
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            false,
            &games,
            Some("gtfo"),
            model.can_play_game("gtfo", &ops),
        ),
        None
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_v_loadout_paste_allowed_on_home_and_game_and_blocked_elsewhere() {
    let (model, dir) = sample_model();
    let games = model.games();

    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PasteLoadout,
            WorkspaceView::Home,
            false,
            false,
            games,
            None,
            false,
        ),
        Some(GlobalShortcutAction::PasteLoadout)
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PasteLoadout,
            WorkspaceView::Game,
            false,
            false,
            games,
            Some("gtfo"),
            false,
        ),
        Some(GlobalShortcutAction::PasteLoadout)
    );

    // Blocked in Settings, dialogs/menus (`dialog_open`), or focused inputs (`search_focused`).
    for (view, input_focused, dialog_or_menu_open) in [
        (WorkspaceView::Settings, false, false),
        (WorkspaceView::Home, false, true),
        (WorkspaceView::Game, false, true),
        (WorkspaceView::Home, true, false),
        (WorkspaceView::Game, true, false),
    ] {
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PasteLoadout,
                view,
                input_focused,
                dialog_or_menu_open,
                games,
                Some("gtfo"),
                false,
            ),
            None,
            "expected None for ({view:?}, input={input_focused}, modal={dialog_or_menu_open})"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn minimized_window_keeps_last_valid_bounds() {
    let valid = rainstaller_core::WindowBounds {
        x: 100.0,
        y: 80.0,
        width: 1160.0,
        height: 760.0,
        maximized: false,
        normal_rect: None,
    };
    let minimized_bogus = rainstaller_core::WindowBounds {
        x: -32000.0,
        y: -32000.0,
        width: 160.0,
        height: 28.0,
        maximized: false,
        normal_rect: None,
    };
    assert_eq!(
        next_persisted_window_bounds(Some(valid), minimized_bogus, true, None),
        Some(valid)
    );
    assert_eq!(
        next_persisted_window_bounds(None, minimized_bogus, true, None),
        None
    );

    let resized = rainstaller_core::WindowBounds {
        x: 150.0,
        y: 90.0,
        width: 1280.0,
        height: 820.0,
        maximized: false,
        normal_rect: None,
    };
    assert_eq!(
        next_persisted_window_bounds(Some(valid), resized, false, None),
        Some(resized)
    );
}

#[test]
fn maximized_and_minimized_preserve_normal_logical_bounds_and_restore_flag() {
    let normal_rect = rainstaller_core::PhysicalRect {
        left: 100,
        top: 80,
        right: 1840,
        bottom: 1220,
    };
    let normal = rainstaller_core::WindowBounds {
        x: 100.0,
        y: 80.0,
        width: 1160.0,
        height: 760.0,
        maximized: false,
        normal_rect: Some(normal_rect),
    };
    let max_frame = rainstaller_core::WindowBounds {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1040.0,
        maximized: true,
        normal_rect: None,
    };
    let after_max =
        next_persisted_window_bounds(Some(normal), max_frame, false, Some((normal_rect, true)));
    assert_eq!(
        after_max,
        Some(rainstaller_core::WindowBounds {
            x: 100.0,
            y: 80.0,
            width: 1160.0,
            height: 760.0,
            maximized: true,
            normal_rect: Some(normal_rect),
        })
    );

    let minimized_bogus = rainstaller_core::WindowBounds {
        x: -32000.0,
        y: -32000.0,
        width: 160.0,
        height: 28.0,
        maximized: false,
        normal_rect: None,
    };
    let after_min =
        next_persisted_window_bounds(after_max, minimized_bogus, true, Some((normal_rect, true)));
    assert_eq!(after_min, after_max);

    assert_eq!(
        next_persisted_window_bounds(Some(normal), minimized_bogus, true, None),
        Some(normal)
    );
}

#[test]
fn normal_resize_without_native_placement_clears_stale_normal_rect() {
    let stale_rect = rainstaller_core::PhysicalRect {
        left: 100,
        top: 80,
        right: 1840,
        bottom: 1220,
    };
    let prev = rainstaller_core::WindowBounds {
        x: 100.0,
        y: 80.0,
        width: 1160.0,
        height: 760.0,
        maximized: false,
        normal_rect: Some(stale_rect),
    };
    let resized = rainstaller_core::WindowBounds {
        x: 240.0,
        y: 120.0,
        width: 1400.0,
        height: 900.0,
        maximized: false,
        normal_rect: None,
    };
    assert_eq!(
        next_persisted_window_bounds(Some(prev), resized, false, None),
        Some(rainstaller_core::WindowBounds {
            x: 240.0,
            y: 120.0,
            width: 1400.0,
            height: 900.0,
            maximized: false,
            normal_rect: None,
        })
    );
}

#[test]
fn step_focused_mod_starts_at_first_or_last_and_clamps_bounds() {
    let ids: Vec<String> = vec!["a".into(), "b".into(), "c".into()];

    // Empty list returns None.
    assert_eq!(step_focused_mod(&[], None, 1), None);
    assert_eq!(step_focused_mod(&[], Some("a"), -1), None);

    // From None: Down starts at first, Up starts at last.
    assert_eq!(step_focused_mod(&ids, None, 1).as_deref(), Some("a"));
    assert_eq!(step_focused_mod(&ids, None, -1).as_deref(), Some("c"));

    // Stepping forward and clamping at bottom.
    assert_eq!(step_focused_mod(&ids, Some("a"), 1).as_deref(), Some("b"));
    assert_eq!(step_focused_mod(&ids, Some("c"), 1).as_deref(), Some("c"));

    // Stepping backward and clamping at top.
    assert_eq!(step_focused_mod(&ids, Some("b"), -1).as_deref(), Some("a"));
    assert_eq!(step_focused_mod(&ids, Some("a"), -1).as_deref(), Some("a"));

    // Stale id not in visible list resets cleanly to first/last.
    assert_eq!(
        step_focused_mod(&ids, Some("gone"), 1).as_deref(),
        Some("a")
    );
    assert_eq!(
        step_focused_mod(&ids, Some("gone"), -1).as_deref(),
        Some("c")
    );
}

#[test]
fn sync_focused_mod_clears_when_visible_list_empty_or_mod_filtered_out() {
    let ids: Vec<String> = vec!["a".into(), "b".into()];

    assert_eq!(sync_focused_mod(&ids, Some("b")).as_deref(), Some("b"));
    assert_eq!(sync_focused_mod(&ids, Some("c")), None);
    assert_eq!(sync_focused_mod(&[], Some("a")), None);
    assert_eq!(sync_focused_mod(&ids, None), None);
}

#[test]
fn filter_search_and_game_switch_reset_or_clamp_focused_mod() {
    let (mut model, dir) = sample_model();
    model.active_view = WorkspaceView::Game;
    model.focused_mod_id = Some("m-other".into());
    model.keyboard_nav_active = true;

    // Visible in All filter -> preserved.
    model.sync_focused_mod_for_active_game();
    assert_eq!(model.focused_mod_id.as_deref(), Some("m-other"));
    assert!(model.keyboard_nav_active);

    // Switching to Installed filters out m-other -> cleared.
    model.filter = ModFilter::Installed;
    model.sync_focused_mod_for_active_game();
    assert_eq!(model.focused_mod_id, None);
    assert!(!model.keyboard_nav_active);

    // Searching narrows to z-plugin -> preserved while matching, cleared when non-matching.
    model.filter = ModFilter::All;
    model.focused_mod_id = Some("z-plugin".into());
    model.keyboard_nav_active = true;
    model.search_query = "zeta".into();
    model.sync_focused_mod_for_active_game();
    assert_eq!(model.focused_mod_id.as_deref(), Some("z-plugin"));

    model.search_query = "no-such-mod".into();
    model.sync_focused_mod_for_active_game();
    assert_eq!(model.focused_mod_id, None);
    assert!(!model.keyboard_nav_active);

    // Switching games clears focused_mod_id and keyboard_nav_active.
    model.search_query.clear();
    model.focused_mod_id = Some("b-fw".into());
    model.keyboard_nav_active = true;
    model.select_game("ror2", ModFilter::All);
    assert_eq!(model.focused_mod_id, None);
    assert!(!model.keyboard_nav_active);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn row_key_action_ignored_when_search_focused_or_dialog_open() {
    let visible: Vec<String> = vec!["b-fw".into(), "a-lib".into(), "z-plugin".into()];

    for key in [
        ModRowKeyInput::Up,
        ModRowKeyInput::Down,
        ModRowKeyInput::Space,
        ModRowKeyInput::Enter,
    ] {
        // Search/text input focused -> ignored.
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Game,
                true,
                false,
                true,
                &visible,
                Some("b-fw")
            ),
            None
        );
        // Dialog open -> ignored.
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Game,
                false,
                true,
                true,
                &visible,
                Some("b-fw")
            ),
            None
        );
        // Non-game views -> ignored.
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Home,
                false,
                false,
                true,
                &visible,
                Some("b-fw")
            ),
            None
        );
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Settings,
                false,
                false,
                true,
                &visible,
                Some("b-fw")
            ),
            None
        );
    }

    // Space/Enter ignored when keyboard focus ring is not visible (e.g. after pointer click).
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Space,
            WorkspaceView::Game,
            false,
            false,
            false,
            &visible,
            Some("a-lib"),
        ),
        None
    );
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Enter,
            WorkspaceView::Game,
            false,
            false,
            false,
            &visible,
            Some("a-lib"),
        ),
        None
    );

    // Active in Game view when unlocked.
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Down,
            WorkspaceView::Game,
            false,
            false,
            false,
            &visible,
            Some("b-fw"),
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "a-lib".into(),
            index: 1,
        })
    );
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Space,
            WorkspaceView::Game,
            false,
            false,
            true,
            &visible,
            Some("a-lib"),
        ),
        Some(ModRowKeyAction::ToggleOrInstall("a-lib".into()))
    );
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Enter,
            WorkspaceView::Game,
            false,
            false,
            true,
            &visible,
            Some("a-lib"),
        ),
        Some(ModRowKeyAction::Inspect("a-lib".into()))
    );
}

#[test]
fn dismissed_version_hides_only_matching_version_and_resurfaces_on_newer_release() {
    assert_eq!(normalize_version_tag("v0.1.5"), "0.1.5");
    assert_eq!(normalize_version_tag("  V0.1.5  "), "0.1.5");
    assert_eq!(normalize_version_tag("0.1.5"), "0.1.5");
    assert_eq!(normalize_version_tag("vv0.1.5"), "0.1.5");
    assert_eq!(normalize_version_tag("   "), "");

    assert!(!is_update_dismissed(None, "v0.1.5"));
    assert!(!is_update_dismissed(Some(""), "v0.1.5"));
    assert!(is_update_dismissed(Some("0.1.5"), "v0.1.5"));
    assert!(is_update_dismissed(Some("v0.1.5"), "0.1.5"));
    assert!(!is_update_dismissed(Some("v0.1.5"), "v0.1.6"));

    let info_015 = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "v0.1.5".into(),
        has_update: true,
        ..Default::default()
    };
    let info_016 = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "0.1.6".into(),
        has_update: true,
        ..Default::default()
    };
    let info_no_update = UpdateInfo {
        current_version: "0.1.5".into(),
        latest_version: "0.1.5".into(),
        has_update: false,
        ..Default::default()
    };
    let pending_015 = rainstaller_core::PendingUpdate {
        version: "0.1.5".into(),
        sha256: "a".repeat(64),
        size_bytes: 1024,
        exe_filename: "Rainstaller-0.1.5.exe".into(),
        notes: String::new(),
        published_at: None,
        release_url: String::new(),
    };
    let pending_016 = rainstaller_core::PendingUpdate {
        version: "v0.1.6".into(),
        ..pending_015.clone()
    };

    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Available(info_015.clone()),
        None
    ));
    assert!(!should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Available(info_no_update),
        None
    ));
    assert!(!should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Available(info_015.clone()),
        Some("0.1.5")
    ));
    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Available(info_016.clone()),
        Some("0.1.5")
    ));

    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Downloading {
            info: info_015.clone(),
            downloaded: 10,
            total: Some(100),
        },
        None
    ));
    assert!(!should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Downloading {
            info: info_015,
            downloaded: 10,
            total: Some(100),
        },
        Some("v0.1.5")
    ));
    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Downloading {
            info: info_016,
            downloaded: 10,
            total: Some(100),
        },
        Some("v0.1.5")
    ));

    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Ready(pending_015.clone()),
        None
    ));
    assert!(!should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Ready(pending_015),
        Some("v0.1.5")
    ));
    assert!(should_show_update_pill(
        &rainstaller_core::AppUpdateStatus::Ready(pending_016),
        Some("v0.1.5")
    ));

    for hidden in [
        rainstaller_core::AppUpdateStatus::Idle,
        rainstaller_core::AppUpdateStatus::Checking,
        rainstaller_core::AppUpdateStatus::UpToDate { checked_at: None },
        rainstaller_core::AppUpdateStatus::Installing,
        rainstaller_core::AppUpdateStatus::Failed {
            message: "boom".into(),
            retryable_info: None,
        },
    ] {
        assert!(!should_show_update_pill(&hidden, None));
    }
}

#[test]
fn update_dialog_counts_as_open_dialog_blocking_mod_row_shortcuts() {
    let dir = std::env::temp_dir().join(format!(
        "rainstaller-update-dlg-test-{}",
        std::process::id()
    ));
    let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
    let mut model = AppModel::new(engine);
    let visible = vec!["m1".to_string(), "m2".to_string()];

    assert!(!model.is_dialog_open());
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Space,
            WorkspaceView::Game,
            false,
            model.is_dialog_open(),
            true,
            &visible,
            Some("m1"),
        ),
        Some(ModRowKeyAction::ToggleOrInstall("m1".into()))
    );

    model.update_dialog = Some(UpdateDialogMode::Update);
    assert!(model.is_dialog_open());
    for key in [
        ModRowKeyInput::Up,
        ModRowKeyInput::Down,
        ModRowKeyInput::Space,
        ModRowKeyInput::Enter,
    ] {
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                true,
                &visible,
                Some("m1"),
            ),
            None
        );
    }
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Game,
            false,
            model.is_dialog_open(),
            &[],
            Some("g1"),
            true,
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            model.is_dialog_open(),
            &[],
            Some("g1"),
            true,
        ),
        None
    );

    model.update_dialog = Some(UpdateDialogMode::WhatsNew {
        applied: rainstaller_core::AppliedUpdate {
            version: "0.1.5".into(),
            notes: "Hello".into(),
            published_at: None,
        },
        just_updated: true,
    });
    assert!(model.is_dialog_open());

    model.update_dialog = None;
    assert!(!model.is_dialog_open());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn should_announce_update_fires_once_on_ready_when_auto_download_and_on_available_when_manual() {
    let info = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "v0.1.5".into(),
        has_update: true,
        ..Default::default()
    };
    let info_no_update = UpdateInfo {
        current_version: "0.1.5".into(),
        latest_version: "0.1.5".into(),
        has_update: false,
        ..Default::default()
    };
    let pending = rainstaller_core::PendingUpdate {
        version: "0.1.5".into(),
        sha256: "a".repeat(64),
        size_bytes: 2048,
        exe_filename: "Rainstaller-0.1.5.exe".into(),
        notes: "Notes".into(),
        published_at: None,
        release_url: String::new(),
    };

    // auto_download == true: only Ready announces, not Available or Downloading
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Available(info.clone()), true, None, None),
        None
    );
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 50,
                total: Some(100),
            },
            true,
            None,
            None,
        ),
        None
    );
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Ready(pending.clone()), true, None, None),
        Some("0.1.5".to_string())
    );
    // Already announced -> None
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Ready(pending.clone()),
            true,
            None,
            Some("v0.1.5"),
        ),
        None
    );

    // auto_download == false: Available (with has_update) and Ready announce once
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Available(info.clone()), false, None, None),
        Some("0.1.5".to_string())
    );
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Available(info_no_update),
            false,
            None,
            None
        ),
        None
    );
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Available(info.clone()),
            false,
            None,
            Some("0.1.5"),
        ),
        None
    );
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Ready(pending.clone()), false, None, None),
        Some("0.1.5".to_string())
    );
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Ready(pending), false, None, Some("0.1.5"),),
        None
    );
    assert_eq!(
        should_announce_update(&AppUpdateStatus::Idle, false, None, None),
        None
    );
}

#[test]
fn should_announce_update_respects_dismissed_and_resets_for_newer_version() {
    let info_015 = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "v0.1.5".into(),
        has_update: true,
        ..Default::default()
    };
    let info_016 = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "v0.1.6".into(),
        has_update: true,
        ..Default::default()
    };
    let pending_015 = rainstaller_core::PendingUpdate {
        version: "0.1.5".into(),
        sha256: "b".repeat(64),
        size_bytes: 1024,
        exe_filename: "Rainstaller-0.1.5.exe".into(),
        notes: String::new(),
        published_at: None,
        release_url: String::new(),
    };
    let pending_016 = rainstaller_core::PendingUpdate {
        version: "v0.1.6".into(),
        ..pending_015.clone()
    };

    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Ready(pending_015.clone()),
            true,
            Some("v0.1.5"),
            None,
        ),
        None
    );
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Available(info_015),
            false,
            Some("0.1.5"),
            None,
        ),
        None
    );
    // Newer version resurfaces even when 0.1.5 was both dismissed and announced.
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Ready(pending_016),
            true,
            Some("0.1.5"),
            Some("0.1.5"),
        ),
        Some("0.1.6".to_string())
    );
    assert_eq!(
        should_announce_update(
            &AppUpdateStatus::Available(info_016),
            false,
            Some("0.1.5"),
            Some("v0.1.5"),
        ),
        Some("0.1.6".to_string())
    );
}

#[test]
fn updated_flag_resolution_opens_whats_new_or_toast_and_ignores_mismatch() {
    let applied = AppliedUpdate {
        version: "v0.1.5".into(),
        notes: "### What's New\n- Cool stuff".into(),
        published_at: Some("2026-12-29T00:00:00Z".into()),
    };

    // Flag off -> never opens even if applied matches
    assert_eq!(
        resolve_updated_launch(false, Some(applied.clone()), "0.1.5", true),
        UpdatedLaunchOutcome::None
    );
    // Missing applied -> None
    assert_eq!(
        resolve_updated_launch(true, None, "0.1.5", true),
        UpdatedLaunchOutcome::None
    );
    // Stale / mismatched version -> None (never shows stale notes)
    assert_eq!(
        resolve_updated_launch(true, Some(applied.clone()), "0.1.6", true),
        UpdatedLaunchOutcome::None
    );
    assert_eq!(
        resolve_updated_launch(true, Some(applied.clone()), "0.1.6", false),
        UpdatedLaunchOutcome::None
    );
    // Matching version + show_whats_new = true -> OpenWhatsNew
    assert_eq!(
        resolve_updated_launch(true, Some(applied.clone()), "0.1.5", true),
        UpdatedLaunchOutcome::OpenWhatsNew(applied.clone())
    );
    // Matching version + show_whats_new = false -> ShowToast
    assert_eq!(
        resolve_updated_launch(true, Some(applied), "0.1.5", false),
        UpdatedLaunchOutcome::ShowToast("Updated to Rainstaller v0.1.5".into())
    );
}

#[test]
fn should_apply_incoming_update_status_guards_active_transfer_install_and_ready() {
    let info = UpdateInfo {
        current_version: "0.1.4".into(),
        latest_version: "v0.1.5".into(),
        has_update: true,
        exe_url: "https://example.invalid/Rainstaller.exe".into(),
        sha256_url: "https://example.invalid/Rainstaller.exe.sha256".into(),
        ..Default::default()
    };
    let pending = rainstaller_core::PendingUpdate {
        version: "v0.1.5".into(),
        sha256: "a".repeat(64),
        size_bytes: 1024,
        exe_filename: "Rainstaller-0.1.5.exe".into(),
        notes: String::new(),
        published_at: None,
        release_url: String::new(),
    };
    let downloading = AppUpdateStatus::Downloading {
        info: info.clone(),
        downloaded: 256,
        total: Some(1024),
    };
    let ready = AppUpdateStatus::Ready(pending);
    let available = AppUpdateStatus::Available(info.clone());
    let up_to_date = AppUpdateStatus::UpToDate { checked_at: None };
    let non_retry_failed = AppUpdateStatus::Failed {
        message: "network".into(),
        retryable_info: None,
    };
    let retry_failed = AppUpdateStatus::Failed {
        message: "download".into(),
        retryable_info: Some(info),
    };

    // Downloading blocks overlapping check statuses and non-retryable check failures.
    for blocked in [
        &AppUpdateStatus::Idle,
        &AppUpdateStatus::Checking,
        &up_to_date,
        &available,
        &non_retry_failed,
    ] {
        assert!(!should_apply_incoming_update_status(&downloading, blocked));
    }
    for allowed in [
        &downloading,
        &ready,
        &AppUpdateStatus::Installing,
        &retry_failed,
    ] {
        assert!(should_apply_incoming_update_status(&downloading, allowed));
    }

    // Installing blocks all non-install/non-failure updates.
    for blocked in [
        &AppUpdateStatus::Idle,
        &AppUpdateStatus::Checking,
        &up_to_date,
        &available,
        &downloading,
        &ready,
    ] {
        assert!(!should_apply_incoming_update_status(
            &AppUpdateStatus::Installing,
            blocked
        ));
    }
    assert!(should_apply_incoming_update_status(
        &AppUpdateStatus::Installing,
        &non_retry_failed
    ));
    assert!(should_apply_incoming_update_status(
        &AppUpdateStatus::Installing,
        &retry_failed
    ));

    // Ready blocks non-retryable check failures but permits newer Available or Installing.
    assert!(!should_apply_incoming_update_status(
        &ready,
        &non_retry_failed
    ));
    assert!(should_apply_incoming_update_status(&ready, &available));
    assert!(should_apply_incoming_update_status(
        &ready,
        &AppUpdateStatus::Installing
    ));

    // Normal idle/checking states accept incoming statuses.
    assert!(should_apply_incoming_update_status(
        &AppUpdateStatus::Idle,
        &available
    ));
    assert!(should_apply_incoming_update_status(
        &AppUpdateStatus::Checking,
        &non_retry_failed
    ));
}

#[test]
fn copy_loadout_toast_message_formats_singular_plural_and_skipped() {
    let single = ExportLoadoutResult {
        code: "RAIN1-test".into(),
        game_id: "gtfo".into(),
        included_count: 1,
        skipped_unlisted: 0,
    };
    assert_eq!(
        copy_loadout_toast_message("GTFO", &single),
        "Copied GTFO loadout (1 mod)"
    );

    let multi = ExportLoadoutResult {
        included_count: 4,
        ..single.clone()
    };
    assert_eq!(
        copy_loadout_toast_message("GTFO", &multi),
        "Copied GTFO loadout (4 mods)"
    );

    let skipped = ExportLoadoutResult {
        included_count: 3,
        skipped_unlisted: 2,
        ..single
    };
    assert_eq!(
        copy_loadout_toast_message("GTFO", &skipped),
        "Copied GTFO loadout (3 mods; 2 unlisted skipped)"
    );
}

#[test]
fn enabled_catalog_mod_count_skips_disabled_and_unlisted_mods() {
    let dir = std::env::temp_dir().join(format!(
        "rainstaller-enabled-cat-count-{}",
        std::process::id()
    ));
    let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
    let mut model = AppModel::new(engine);

    assert_eq!(model.enabled_catalog_mod_count("gtfo"), 0);

    let mk_mod = |id: &str, game_id: &str| rainstaller_core::Mod {
        id: id.into(),
        game_id: game_id.into(),
        name: id.into(),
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
        download: rainstaller_core::ModDownload {
            urls: vec!["https://example.invalid/m.zip".into()],
            filename: "m.zip".into(),
            size_bytes: 100,
            sha256: "a".repeat(64),
        },
        install: rainstaller_core::ModInstall {
            install_type: "archive".into(),
            target_dir: "BepInEx".into(),
            target_name: None,
            archive_root: None,
            strip_components: 0,
            exclude: vec![],
            preserve_paths: vec![],
        },
        unsupported_strategy: false,
        requires_app_update: false,
    };
    model.apply_catalog(Catalog {
        schema_version: 2,
        catalog_id: "c".into(),
        catalog_name: "C".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: rainstaller_core::GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        }],
        mods: vec![
            mk_mod("m1", "gtfo"),
            mk_mod("m2", "gtfo"),
            mk_mod("other", "ror2"),
        ],
    });

    let mk_inst = |id: &str, enabled: bool| InstalledMod {
        id: id.into(),
        game_id: "gtfo".into(),
        name: id.into(),
        version: "1.0.0".into(),
        role: "plugin".into(),
        enabled,
        status: ModStatus::Ok,
        requires: vec![],
        conflicts: vec![],
        installed_at: String::new(),
        updated_at: String::new(),
        files: vec![],
    };
    let mut gs = GameState::default();
    gs.mods.insert("m1".into(), mk_inst("m1", true));
    gs.mods.insert("m2".into(), mk_inst("m2", false));
    gs.mods.insert("unlisted".into(), mk_inst("unlisted", true));
    gs.mods.insert("other".into(), mk_inst("other", true));
    model.set_game_state("gtfo".into(), gs);

    assert_eq!(model.enabled_catalog_mod_count("gtfo"), 1);
    assert_eq!(model.enabled_catalog_mod_count("ror2"), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_loadout_dialog_counts_as_open_dialog_blocking_mod_row_shortcuts() {
    let dir = std::env::temp_dir().join(format!(
        "rainstaller-import-loadout-dlg-test-{}",
        std::process::id()
    ));
    let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
    let mut model = AppModel::new(engine);
    let visible = vec!["m1".to_string(), "m2".to_string()];

    assert!(!model.is_dialog_open());
    model.import_loadout_dialog = Some(ImportLoadoutState::default());
    assert!(model.is_dialog_open());

    for key in [
        ModRowKeyInput::Up,
        ModRowKeyInput::Down,
        ModRowKeyInput::Space,
        ModRowKeyInput::Enter,
    ] {
        assert_eq!(
            resolve_mod_row_key(
                key,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                true,
                &visible,
                Some("m1"),
            ),
            None
        );
    }
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::SlashSearch,
            WorkspaceView::Game,
            false,
            model.is_dialog_open(),
            &[],
            Some("g1"),
            true,
        ),
        None
    );
    assert_eq!(
        resolve_global_shortcut(
            GlobalShortcutInput::PlayGame,
            WorkspaceView::Game,
            false,
            model.is_dialog_open(),
            &[],
            Some("g1"),
            true,
        ),
        None
    );

    model.import_loadout_dialog = None;
    assert!(!model.is_dialog_open());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mod_row_keys_blocked_gates_overlay_inspector_but_not_docked_inspector() {
    let ids = vec!["a".to_string(), "b".to_string()];

    let docked_blocked = mod_row_keys_blocked(false, true, false);
    assert!(!docked_blocked);
    assert_eq!(
        resolve_mod_row_key(
            ModRowKeyInput::Down,
            WorkspaceView::Game,
            false,
            docked_blocked,
            true,
            &ids,
            Some("a"),
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "b".to_string(),
            index: 1,
        })
    );

    let overlay_blocked = mod_row_keys_blocked(false, true, true);
    assert!(overlay_blocked);
    for input in [
        ModRowKeyInput::Up,
        ModRowKeyInput::Down,
        ModRowKeyInput::Space,
        ModRowKeyInput::Enter,
    ] {
        assert_eq!(
            resolve_mod_row_key(
                input,
                WorkspaceView::Game,
                false,
                overlay_blocked,
                true,
                &ids,
                Some("a"),
            ),
            None
        );
    }

    assert!(!mod_row_keys_blocked(false, false, true));
    assert!(mod_row_keys_blocked(true, false, false));
}

#[test]
fn derived_cache_reuses_arc_and_counts_without_rebuilding() {
    let (mut model, dir) = sample_model();
    let (merged_before, filtered_before) = model.cache_stats();

    let merged1 = model.merged_mods("gtfo");
    assert_eq!(model.cache_stats(), (merged_before + 1, filtered_before));

    let counts1 = model.counts_for_game("gtfo");
    let merged2 = model.merged_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&merged1, &merged2));
    assert_eq!(model.cache_stats(), (merged_before + 1, filtered_before));
    assert_eq!(
        counts1,
        GameCounts {
            all: 5,
            installed: 3,
            enabled: 2,
            updates: 1,
        }
    );

    let filtered1 = model.filtered_mods("gtfo");
    let filtered2 = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&merged1, &filtered1));
    assert!(std::sync::Arc::ptr_eq(&filtered1, &filtered2));
    assert_eq!(model.cache_stats().0, merged_before + 1);

    model.search_query = "  ALICE  ".into();
    let search1 = model.filtered_mods("gtfo");
    let builds_after_search = model.cache_stats();
    assert_eq!(search1.len(), 1);
    assert_eq!(search1[0].id, "z-plugin");

    model.search_query = "ALICE".into();
    let search2 = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&search1, &search2));
    assert_eq!(model.cache_stats(), builds_after_search);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn derived_cache_invalidates_on_catalog_game_state_filter_search_and_game_id() {
    let (mut model, dir) = sample_model();
    let initial_rev = model.state_revision();
    let initial_merged = model.merged_mods("gtfo");
    let initial_filtered = model.filtered_mods("gtfo");
    assert_eq!(model.cache_stats().0, 1);

    // Filter change invalidates filtered cache without rebuilding merged cache.
    model.filter = ModFilter::Updates;
    let updates_only = model.filtered_mods("gtfo");
    assert!(!std::sync::Arc::ptr_eq(&initial_filtered, &updates_only));
    assert_eq!(updates_only.len(), 1);
    assert_eq!(updates_only[0].id, "z-plugin");
    assert_eq!(model.cache_stats().0, 1);

    // Search change invalidates filtered cache without rebuilding merged cache.
    model.filter = ModFilter::All;
    model.search_query = "coop".into();
    let coop_only = model.filtered_mods("gtfo");
    assert_eq!(coop_only.len(), 1);
    assert_eq!(coop_only[0].id, "m-other");
    assert_eq!(model.cache_stats().0, 1);

    // GameState mutation bumps revision and invalidates merged + counts + filtered.
    model.search_query.clear();
    let mut updated_gs = model.game_state("gtfo").cloned().unwrap_or_default();
    updated_gs.mods.insert(
        "z-plugin".into(),
        installed_mod("z-plugin", "Zeta", "2.0.0", "plugin", false, ModStatus::Ok),
    );
    let mut middle_inst = installed_mod(
        "m-other",
        "Beta Mod",
        "1.2.0",
        "plugin",
        true,
        ModStatus::MissingPayload,
    );
    middle_inst.conflicts = vec!["z-plugin".into()];
    updated_gs.mods.insert("m-other".into(), middle_inst);
    model.set_game_state("gtfo".into(), updated_gs);
    assert!(model.state_revision() > initial_rev);

    let rev_after_gs = model.state_revision();
    let merged_after_gs = model.merged_mods("gtfo");
    assert!(!std::sync::Arc::ptr_eq(&initial_merged, &merged_after_gs));
    assert_eq!(
        model.counts_for_game("gtfo"),
        GameCounts {
            all: 5,
            installed: 4,
            enabled: 2,
            updates: 0,
        }
    );
    let middle = merged_after_gs
        .iter()
        .find(|m| m.id == "m-other")
        .expect("m-other");
    assert_eq!(middle.status, ModStatus::MissingPayload);
    let zeta = merged_after_gs
        .iter()
        .find(|m| m.id == "z-plugin")
        .expect("z-plugin");
    assert_eq!(zeta.active_conflicts, vec!["m-other".to_string()]);

    // Catalog mutation bumps revision and updates another game independently.
    let mut next_cat = model.catalog().cloned().expect("catalog");
    next_cat.games.push(Game {
        id: "ror2".into(),
        name: "Risk of Rain 2".into(),
        detect: GameDetect {
            steam_app_id: Some(632360),
            steam_folder_name: Some("Risk of Rain 2".into()),
            executable: "Risk of Rain 2.exe".into(),
        },
    });
    let mut ror2_core = catalog_mod(
        "r-core",
        "RoR2 Core",
        "1.0.0",
        Some("framework"),
        "Core framework",
        Some("Dev"),
        &["core"],
    );
    ror2_core.game_id = "ror2".into();
    next_cat.mods.push(ror2_core);
    if let Some(z) = next_cat.mods.iter_mut().find(|m| m.id == "z-plugin") {
        z.version = "3.0.0".into();
    }
    model.apply_catalog(next_cat);
    assert!(model.state_revision() > rev_after_gs);
    assert_eq!(model.counts_for_game("gtfo").updates, 1);

    let ror2_filtered = model.filtered_mods("ror2");
    assert_eq!(ror2_filtered.len(), 1);
    assert_eq!(ror2_filtered[0].id, "r-core");
    assert_eq!(model.counts_for_game("ror2").all, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn derived_cache_preserves_case_insensitive_sort_order_and_unicode_search() {
    let (engine, dir) = test_engine();
    let mut model = AppModel::new(engine);
    let mk_g1 = |id, name, role, author, tags| {
        let mut m = catalog_mod(id, name, "1.0.0", role, "", author, tags);
        m.game_id = "g1".into();
        m
    };
    model.apply_catalog(Catalog {
        schema_version: 2,
        catalog_id: "cat".into(),
        catalog_name: "SortTest".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "g1".into(),
            name: "Game 1".into(),
            detect: GameDetect {
                steam_app_id: Some(1),
                steam_folder_name: None,
                executable: "g1.exe".into(),
            },
        }],
        mods: vec![
            mk_g1("p-z", "beta", None, Some("Élodie"), &["Café"]),
            mk_g1("p-b", "Alpha", None, None, &[]),
            mk_g1("p-a", "alpha", None, None, &[]),
            mk_g1("l-1", "ZebraLib", Some("library"), None, &[]),
            mk_g1("f-1", "ZuluFW", Some("framework"), None, &[]),
        ],
    });

    let merged = model.merged_mods("g1");
    let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["f-1", "l-1", "p-a", "p-b", "p-z"]);

    model.search_query = "élodie".into();
    let by_author = model.filtered_mods("g1");
    assert_eq!(by_author.len(), 1);
    assert_eq!(by_author[0].id, "p-z");

    model.search_query = "CAFÉ".into();
    let by_tag = model.filtered_mods("g1");
    assert_eq!(by_tag.len(), 1);
    assert_eq!(by_tag[0].id, "p-z");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mod_role_filter_classifies_known_none_and_unrecognized_roles() {
    let mk = |role: Option<&str>| {
        let mut item = MergedModItem {
            id: "m".into(),
            game_id: "gtfo".into(),
            name: "M".into(),
            summary: String::new(),
            description: None,
            author: None,
            version: "1.0.0".into(),
            installed_version: None,
            role: role.map(Into::into),
            tags: Vec::new(),
            requires: Vec::new(),
            min_app_version: None,
            requires_app_update: false,
            recommends: Vec::new(),
            active_conflicts: Vec::new(),
            download_size: None,
            installed: None,
            enabled: false,
            status: ModStatus::Ok,
            has_update: false,
            unlisted: false,
            unsupported_strategy: false,
        };
        item.role = role.map(Into::into);
        item
    };

    for dep_role in [Some("framework"), Some("LIBRARY"), Some("  Library ")] {
        let item = mk(dep_role);
        assert!(ModRoleFilter::All.matches(&item));
        assert!(!ModRoleFilter::ModsOnly.matches(&item));
        assert!(ModRoleFilter::LibrariesAndFrameworks.matches(&item));
    }

    for mod_role in [
        Some("plugin"),
        Some("PLUGIN"),
        None,
        Some(""),
        Some("custom-role"),
    ] {
        let item = mk(mod_role);
        assert!(ModRoleFilter::All.matches(&item));
        assert!(ModRoleFilter::ModsOnly.matches(&item));
        assert!(!ModRoleFilter::LibrariesAndFrameworks.matches(&item));
    }
}

#[test]
fn mod_state_filter_matches_enabled_disabled_not_installed_and_attention_reasons() {
    let base = || MergedModItem {
        id: "m".into(),
        game_id: "gtfo".into(),
        name: "M".into(),
        summary: String::new(),
        description: None,
        author: None,
        version: "1.0.0".into(),
        installed_version: None,
        role: Some("plugin".into()),
        tags: Vec::new(),
        requires: Vec::new(),
        min_app_version: None,
        requires_app_update: false,
        recommends: Vec::new(),
        active_conflicts: Vec::new(),
        download_size: None,
        installed: None,
        enabled: false,
        status: ModStatus::Ok,
        has_update: false,
        unlisted: false,
        unsupported_strategy: false,
    };

    let not_installed = base();
    assert!(ModStateFilter::All.matches(&not_installed));
    assert!(ModStateFilter::NotInstalled.matches(&not_installed));
    assert!(!ModStateFilter::Enabled.matches(&not_installed));
    assert!(!ModStateFilter::Disabled.matches(&not_installed));
    assert!(!ModStateFilter::NeedsAttention.matches(&not_installed));

    let mut enabled_clean = base();
    enabled_clean.installed = Some(installed_mod(
        "m",
        "M",
        "1.0.0",
        "plugin",
        true,
        ModStatus::Ok,
    ));
    enabled_clean.enabled = true;
    assert!(ModStateFilter::Enabled.matches(&enabled_clean));
    assert!(!ModStateFilter::Disabled.matches(&enabled_clean));
    assert!(!ModStateFilter::NotInstalled.matches(&enabled_clean));
    assert!(!ModStateFilter::NeedsAttention.matches(&enabled_clean));

    let mut disabled_clean = base();
    disabled_clean.installed = Some(installed_mod(
        "m",
        "M",
        "1.0.0",
        "plugin",
        false,
        ModStatus::Ok,
    ));
    assert!(ModStateFilter::Disabled.matches(&disabled_clean));
    assert!(!ModStateFilter::Enabled.matches(&disabled_clean));
    assert!(!ModStateFilter::NeedsAttention.matches(&disabled_clean));

    let mut with_update = enabled_clean.clone();
    with_update.has_update = true;
    assert!(ModStateFilter::NeedsAttention.matches(&with_update));

    let mut missing_payload = disabled_clean.clone();
    missing_payload.status = ModStatus::MissingPayload;
    assert!(ModStateFilter::NeedsAttention.matches(&missing_payload));

    let mut drifted = enabled_clean.clone();
    drifted.status = ModStatus::Drifted;
    assert!(ModStateFilter::NeedsAttention.matches(&drifted));

    let mut conflicted = base();
    conflicted.active_conflicts = vec!["other".into()];
    assert!(ModStateFilter::NeedsAttention.matches(&conflicted));

    let mut app_update = base();
    app_update.requires_app_update = true;
    assert!(ModStateFilter::NeedsAttention.matches(&app_update));

    let mut unsupported = base();
    unsupported.unsupported_strategy = true;
    assert!(ModStateFilter::NeedsAttention.matches(&unsupported));
}

#[test]
fn facet_counts_and_derived_cache_invalidation_and_reuse() {
    let (mut model, dir) = sample_model();

    // Default counts across all 5 sample mods:
    // b-fw (framework, enabled, Drifted), a-lib (library, not installed),
    // z-plugin (plugin, enabled, has_update), m-other (None, not installed),
    // unlisted-x (unlisted, disabled, MissingPayload).
    let c0 = model.facet_counts("gtfo");
    assert_eq!(
        c0,
        FacetCounts {
            all_types: 5,
            mods_only: 3,
            libraries_and_frameworks: 2,
            all_states: 5,
            enabled: 2,
            disabled: 1,
            not_installed: 2,
            needs_attention: 3,
        }
    );

    let initial_filtered = model.filtered_mods("gtfo");
    let stats_initial = model.cache_stats();

    // Changing role_filter invalidates filtered cache without rebuilding merged cache.
    model.role_filter = ModRoleFilter::ModsOnly;
    let mods_only = model.filtered_mods("gtfo");
    assert!(!std::sync::Arc::ptr_eq(&initial_filtered, &mods_only));
    assert_eq!(mods_only.len(), 3);
    let stats_after_role = model.cache_stats();
    assert_eq!(stats_after_role.0, stats_initial.0);
    assert_eq!(stats_after_role.1, stats_initial.1 + 1);

    // Repeated call with unchanged facets reuses cached Arc without rebuild.
    let mods_only_again = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&mods_only, &mods_only_again));
    assert_eq!(model.cache_stats(), stats_after_role);

    // Cross-facet counts: with role=ModsOnly and state=Enabled,
    // Type counts reflect tab + state=Enabled + search (b-fw + z-plugin = 2 total: 1 mod, 1 fw/lib),
    // State counts reflect tab + role=ModsOnly + search (z-plugin enabled, unlisted-x disabled, m-other not installed).
    model.state_filter = ModStateFilter::Enabled;
    let mods_enabled = model.filtered_mods("gtfo");
    assert_eq!(mods_enabled.len(), 1);
    assert_eq!(mods_enabled[0].id, "z-plugin");
    assert_eq!(model.cache_stats().0, stats_initial.0);
    assert_eq!(model.cache_stats().1, stats_after_role.1 + 1);

    let cross = model.facet_counts("gtfo");
    assert_eq!(
        cross,
        FacetCounts {
            all_types: 2,
            mods_only: 1,
            libraries_and_frameworks: 1,
            all_states: 3,
            enabled: 1,
            disabled: 1,
            not_installed: 1,
            needs_attention: 2,
        }
    );

    // Search query narrows both cross-facet groups without breaking counts.
    model.search_query = "bepinex".into();
    let search_cross = model.facet_counts("gtfo");
    assert_eq!(
        search_cross,
        FacetCounts {
            all_types: 1,
            mods_only: 0,
            libraries_and_frameworks: 1,
            all_states: 0,
            enabled: 0,
            disabled: 0,
            not_installed: 0,
            needs_attention: 0,
        }
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn select_game_and_reset_mod_filters_clear_active_facets() {
    let (mut model, dir) = sample_model();
    model.role_filter = ModRoleFilter::LibrariesAndFrameworks;
    model.state_filter = ModStateFilter::NeedsAttention;
    assert!(model.has_active_mod_filters());
    assert_eq!(model.active_mod_filter_count(), 2);

    assert!(model.reset_mod_filters());
    assert!(!model.has_active_mod_filters());
    assert_eq!(model.active_mod_filter_count(), 0);
    assert!(!model.reset_mod_filters());

    model.role_filter = ModRoleFilter::ModsOnly;
    model.state_filter = ModStateFilter::Disabled;
    model.select_game("gtfo", ModFilter::Updates);
    assert_eq!(model.role_filter, ModRoleFilter::All);
    assert_eq!(model.state_filter, ModStateFilter::All);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resolve_mod_list_nav_key_handles_empty_single_and_stride_clamping() {
    let empty: Vec<String> = Vec::new();
    for key in [
        ModListNavKey::Home,
        ModListNavKey::End,
        ModListNavKey::PageUp,
        ModListNavKey::PageDown,
    ] {
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Game,
                true,
                false,
                false,
                &empty,
                None,
                4
            ),
            None
        );
    }

    let single: Vec<String> = vec!["only".into()];
    for key in [
        ModListNavKey::Home,
        ModListNavKey::End,
        ModListNavKey::PageUp,
        ModListNavKey::PageDown,
    ] {
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Game,
                true,
                false,
                false,
                &single,
                Some("only"),
                4
            ),
            Some(ModRowKeyAction::MoveFocus {
                mod_id: "only".into(),
                index: 0,
            })
        );
    }

    let ids: Vec<String> = (0..12).map(|i| format!("m{i}")).collect();
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::Home,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m7"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m0".into(),
            index: 0,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::End,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            None,
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m11".into(),
            index: 11,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageDown,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m2"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m6".into(),
            index: 6,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageDown,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m9"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m11".into(),
            index: 11,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageDown,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            None,
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m4".into(),
            index: 4,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageUp,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m6"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m2".into(),
            index: 2,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageUp,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m2"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m0".into(),
            index: 0,
        })
    );
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageUp,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            None,
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m0".into(),
            index: 0,
        })
    );
    // Zero stride clamps to 1 rather than stalling in place.
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::PageDown,
            WorkspaceView::Game,
            true,
            false,
            false,
            &ids,
            Some("m2"),
            0
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "m3".into(),
            index: 3,
        })
    );
}

#[test]
fn resolve_mod_list_nav_key_gates_on_root_focus_view_input_and_overlay() {
    let ids: Vec<String> = vec!["a".into(), "b".into(), "c".into()];
    for key in [
        ModListNavKey::Home,
        ModListNavKey::End,
        ModListNavKey::PageUp,
        ModListNavKey::PageDown,
    ] {
        // Non-root focus (Tab-focused control or inspector) passes through.
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Game,
                false,
                false,
                false,
                &ids,
                Some("b"),
                4
            ),
            None
        );
        // Active text input passes through.
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Game,
                true,
                true,
                false,
                &ids,
                Some("b"),
                4
            ),
            None
        );
        // Overlay drawer / modal / flyout blocks jump navigation.
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Game,
                true,
                false,
                mod_row_keys_blocked(false, true, true),
                &ids,
                Some("b"),
                4
            ),
            None
        );
        // Non-game views never hijack Home/End/Page keys.
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Home,
                true,
                false,
                false,
                &ids,
                Some("b"),
                4
            ),
            None
        );
        assert_eq!(
            resolve_mod_list_nav_key(
                key,
                WorkspaceView::Settings,
                true,
                false,
                false,
                &ids,
                Some("b"),
                4
            ),
            None
        );
    }

    // Side-by-side inspector with root focus remains navigable.
    assert_eq!(
        resolve_mod_list_nav_key(
            ModListNavKey::End,
            WorkspaceView::Game,
            true,
            false,
            mod_row_keys_blocked(false, true, false),
            &ids,
            Some("a"),
            4
        ),
        Some(ModRowKeyAction::MoveFocus {
            mod_id: "c".into(),
            index: 2,
        })
    );
}

#[test]
fn compute_mod_list_page_stride_derives_visible_rows_or_default() {
    assert_eq!(compute_mod_list_page_stride(592.0, 74.0), 8);
    assert_eq!(compute_mod_list_page_stride(900.0, 74.0), 12);
    assert_eq!(compute_mod_list_page_stride(40.0, 74.0), 1);
    assert_eq!(
        compute_mod_list_page_stride(0.0, 74.0),
        DEFAULT_MOD_LIST_PAGE_STRIDE
    );
    assert_eq!(
        compute_mod_list_page_stride(f32::NAN, 74.0),
        DEFAULT_MOD_LIST_PAGE_STRIDE
    );
    assert_eq!(
        compute_mod_list_page_stride(600.0, 0.0),
        DEFAULT_MOD_LIST_PAGE_STRIDE
    );
}

#[test]
fn tokenized_search_matches_cross_field_tokens_whitespace_and_facet_counts() {
    assert!(tokenize_search_query("   \t\u{00A0}  ").is_empty());
    assert_eq!(
        tokenize_search_query("  DinoRush\tCrossHair  "),
        vec!["dinorush".to_string(), "crosshair".to_string()]
    );

    let (engine, dir) = test_engine();
    let mut model = AppModel::new(engine);
    model.selected_game_id = Some("gtfo".into());
    model.catalog = Some(Catalog {
        schema_version: 2,
        catalog_id: "cat".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        }],
        mods: vec![
            catalog_mod(
                "crosshair-mod",
                "Better Crosshair",
                "1.0.0",
                Some("plugin"),
                "Clean aim reticle",
                Some("Dinorush"),
                &["hud"],
            ),
            catalog_mod(
                "dino-other",
                "Extra Tools",
                "1.0.0",
                Some("library"),
                "Utility library",
                Some("Dinorush"),
                &["core"],
            ),
            catalog_mod(
                "other-crosshair",
                "Crosshair Colors",
                "1.0.0",
                Some("plugin"),
                "Recolors aiming UI",
                Some("SomeoneElse"),
                &["visual"],
            ),
        ],
    });
    let mut gs = GameState::default();
    gs.mods.insert(
        "crosshair-mod".into(),
        installed_mod(
            "crosshair-mod",
            "Better Crosshair",
            "1.0.0",
            "plugin",
            true,
            ModStatus::Ok,
        ),
    );
    model.set_game_state("gtfo".into(), gs);

    // Multi-word cross-field query matches author + name.
    model.search_query = "dinorush crosshair".into();
    let matched = model.filtered_mods("gtfo");
    let ids: Vec<&str> = matched.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["crosshair-mod"]);

    // Facet counts use the same tokenized search predicate.
    let fc = model.facet_counts("gtfo");
    assert_eq!(fc.all_types, 1);
    assert_eq!(fc.mods_only, 1);
    assert_eq!(fc.libraries_and_frameworks, 0);
    assert_eq!(fc.all_states, 1);
    assert_eq!(fc.enabled, 1);
    assert_eq!(fc.not_installed, 0);

    // Whitespace-only query behaves as empty query.
    model.search_query = "  \t\u{00A0}  ".into();
    assert_eq!(model.filtered_mods("gtfo").len(), 3);
    assert_eq!(model.facet_counts("gtfo").all_types, 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mod_sort_modes_and_directions_order_all_comparators_and_keep_none_size_last() {
    use rainstaller_core::{DeployedFile, ModSort, ModSortDir};

    let (engine, dir) = test_engine();
    let mut model = AppModel::new(engine);
    model.selected_game_id = Some("gtfo".into());

    let mut m_fw_disabled = catalog_mod(
        "fw-disabled",
        "Core Loader",
        "1.0.0",
        Some("framework"),
        "Framework",
        Some("Dev"),
        &[],
    );
    m_fw_disabled.download.size_bytes = 5_000;

    let mut m_update = catalog_mod(
        "mod-update",
        "Alpha Update",
        "2.0.0",
        Some("plugin"),
        "Has update",
        Some("Dev"),
        &[],
    );
    m_update.download.size_bytes = 500;

    let mut m_enabled = catalog_mod(
        "mod-enabled",
        "Gamma Enabled",
        "1.0.0",
        Some("plugin"),
        "Enabled",
        Some("Dev"),
        &[],
    );
    m_enabled.download.size_bytes = 2_000;

    let mut m_not_inst_a = catalog_mod(
        "mod-avail-a",
        "Beta Available",
        "1.0.0",
        Some("plugin"),
        "Not installed",
        Some("Dev"),
        &[],
    );
    m_not_inst_a.download.size_bytes = 2_000;

    let mut m_not_inst_lib = catalog_mod(
        "lib-avail",
        "Zeta Library",
        "1.0.0",
        Some("library"),
        "Library not installed",
        Some("Dev"),
        &[],
    );
    m_not_inst_lib.download.size_bytes = 1_000;

    let mut m_drifted = catalog_mod(
        "mod-drifted",
        "Delta Broken",
        "1.0.0",
        Some("plugin"),
        "Broken payload",
        Some("Dev"),
        &[],
    );
    m_drifted.download.size_bytes = 3_000;

    model.catalog = Some(Catalog {
        schema_version: 2,
        catalog_id: "cat".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        }],
        mods: vec![
            m_fw_disabled,
            m_update,
            m_enabled,
            m_not_inst_a,
            m_not_inst_lib,
            m_drifted,
        ],
    });

    let mut gs = GameState::default();
    gs.mods.insert(
        "fw-disabled".into(),
        installed_mod(
            "fw-disabled",
            "Core Loader",
            "1.0.0",
            "framework",
            false,
            ModStatus::Ok,
        ),
    );
    gs.mods.insert(
        "mod-update".into(),
        installed_mod(
            "mod-update",
            "Alpha Update",
            "1.0.0",
            "plugin",
            true,
            ModStatus::Ok,
        ),
    );
    gs.mods.insert(
        "mod-enabled".into(),
        installed_mod(
            "mod-enabled",
            "Gamma Enabled",
            "1.0.0",
            "plugin",
            true,
            ModStatus::Ok,
        ),
    );
    gs.mods.insert(
        "mod-drifted".into(),
        installed_mod(
            "mod-drifted",
            "Delta Broken",
            "1.0.0",
            "plugin",
            true,
            ModStatus::Drifted,
        ),
    );
    let mut unlisted_sized = installed_mod(
        "unlisted-sized",
        "Epsilon Local",
        "0.5.0",
        "plugin",
        false,
        ModStatus::Ok,
    );
    unlisted_sized.files = vec![
        DeployedFile {
            rel_path: "a.dll".into(),
            size: 900,
            sha256: "a".repeat(64),
            backed_up: false,
            preserve: false,
            preserved_on_disable: false,
        },
        DeployedFile {
            rel_path: "b.dll".into(),
            size: 600,
            sha256: "b".repeat(64),
            backed_up: false,
            preserve: false,
            preserved_on_disable: false,
        },
    ];
    gs.mods.insert("unlisted-sized".into(), unlisted_sized);
    // Unlisted installed mod with no recorded files -> effective size None.
    gs.mods.insert(
        "unlisted-nosize".into(),
        installed_mod(
            "unlisted-nosize",
            "Aardvark Unknown",
            "0.1.0",
            "plugin",
            false,
            ModStatus::Ok,
        ),
    );
    model.set_game_state("gtfo".into(), gs);

    let ids_for = |model: &mut AppModel, sort: ModSort, dir_val: ModSortDir| -> Vec<String> {
        model.config.mod_sort = sort;
        model.config.mod_sort_dir = dir_val;
        model
            .filtered_mods("gtfo")
            .iter()
            .map(|m| m.id.clone())
            .collect()
    };

    // Default Asc: framework -> library -> plugin, then name_lower.
    let default_asc = ids_for(&mut model, ModSort::Default, ModSortDir::Asc);
    assert_eq!(
        default_asc,
        vec![
            "fw-disabled",
            "lib-avail",
            "unlisted-nosize",
            "mod-update",
            "mod-avail-a",
            "mod-drifted",
            "unlisted-sized",
            "mod-enabled",
        ]
    );
    // Default Desc: exact reverse.
    let mut expected_default_desc = default_asc.clone();
    expected_default_desc.reverse();
    assert_eq!(
        ids_for(&mut model, ModSort::Default, ModSortDir::Desc),
        expected_default_desc
    );

    // Name Asc: purely name_lower, ignoring role rank.
    let name_asc = ids_for(&mut model, ModSort::Name, ModSortDir::Asc);
    assert_eq!(
        name_asc,
        vec![
            "unlisted-nosize", // Aardvark Unknown
            "mod-update",      // Alpha Update
            "mod-avail-a",     // Beta Available
            "fw-disabled",     // Core Loader
            "mod-drifted",     // Delta Broken
            "unlisted-sized",  // Epsilon Local
            "mod-enabled",     // Gamma Enabled
            "lib-avail",       // Zeta Library
        ]
    );
    let mut expected_name_desc = name_asc.clone();
    expected_name_desc.reverse();
    assert_eq!(
        ids_for(&mut model, ModSort::Name, ModSortDir::Desc),
        expected_name_desc
    );

    // Status Asc: 0=attention, 1=update, 2=enabled, 3=disabled (role-rank tie-break), 4=not installed (role-rank tie-break).
    assert_eq!(
        ids_for(&mut model, ModSort::Status, ModSortDir::Asc),
        vec![
            "mod-drifted",     // rank 0: Drifted
            "mod-update",      // rank 1: has_update
            "mod-enabled",     // rank 2: installed & enabled
            "fw-disabled",     // rank 3: disabled (framework)
            "unlisted-nosize", // rank 3: disabled (plugin, Aardvark)
            "unlisted-sized",  // rank 3: disabled (plugin, Epsilon)
            "lib-avail",       // rank 4: not installed (library)
            "mod-avail-a",     // rank 4: not installed (plugin)
        ]
    );
    // Status Desc: reversed rank (4 -> 3 -> 2 -> 1 -> 0) with stable (role_rank, name_lower, id) tie-breaker.
    assert_eq!(
        ids_for(&mut model, ModSort::Status, ModSortDir::Desc),
        vec![
            "lib-avail",       // rank 4 (library before plugin)
            "mod-avail-a",     // rank 4
            "fw-disabled",     // rank 3 (framework before plugins, Aardvark before Epsilon)
            "unlisted-nosize", // rank 3
            "unlisted-sized",  // rank 3
            "mod-enabled",     // rank 2
            "mod-update",      // rank 1
            "mod-drifted",     // rank 0
        ]
    );

    // Size Asc: 500, 1000, 1500 (files sum), 2000 (Beta before Gamma), 3000, 5000, None LAST.
    assert_eq!(
        ids_for(&mut model, ModSort::Size, ModSortDir::Asc),
        vec![
            "mod-update",      // 500
            "lib-avail",       // 1000
            "unlisted-sized",  // 1500 (900 + 600)
            "mod-avail-a",     // 2000 (Beta Available)
            "mod-enabled",     // 2000 (Gamma Enabled)
            "mod-drifted",     // 3000
            "fw-disabled",     // 5000
            "unlisted-nosize", // None -> always last
        ]
    );
    // Size Desc: 5000, 3000, 2000 (stable Beta before Gamma), 1500, 1000, 500, None LAST.
    assert_eq!(
        ids_for(&mut model, ModSort::Size, ModSortDir::Desc),
        vec![
            "fw-disabled",     // 5000
            "mod-drifted",     // 3000
            "mod-avail-a",     // 2000 (Beta Available)
            "mod-enabled",     // 2000 (Gamma Enabled)
            "unlisted-sized",  // 1500
            "lib-avail",       // 1000
            "mod-update",      // 500
            "unlisted-nosize", // None -> always last
        ]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn derived_cache_invalidates_on_sort_and_dir_changes_and_gates_fast_path() {
    use rainstaller_core::{ModSort, ModSortDir};

    let (mut model, dir) = sample_model();
    let merged = model.merged_mods("gtfo");
    let default_filtered = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&merged, &default_filtered));
    let (merged_builds_0, filtered_builds_0) = model.cache_stats();

    // Switching direction away from Default+Asc bypasses fast path and rebuilds filtered only.
    model.config.mod_sort_dir = ModSortDir::Desc;
    let desc_filtered = model.filtered_mods("gtfo");
    assert!(!std::sync::Arc::ptr_eq(&merged, &desc_filtered));
    assert_eq!(
        model.cache_stats(),
        (merged_builds_0, filtered_builds_0 + 1)
    );

    // Repeated call with same sort/dir hits cache.
    let desc_filtered_2 = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&desc_filtered, &desc_filtered_2));
    assert_eq!(
        model.cache_stats(),
        (merged_builds_0, filtered_builds_0 + 1)
    );

    // Switching sort mode invalidates filtered cache without rebuilding merged.
    model.config.mod_sort = ModSort::Name;
    let name_desc = model.filtered_mods("gtfo");
    assert!(!std::sync::Arc::ptr_eq(&desc_filtered, &name_desc));
    assert_eq!(
        model.cache_stats(),
        (merged_builds_0, filtered_builds_0 + 2)
    );

    // Switching back to Default+Asc uses Arc::clone fast path again.
    model.config.mod_sort = ModSort::Default;
    model.config.mod_sort_dir = ModSortDir::Asc;
    let restored = model.filtered_mods("gtfo");
    assert!(std::sync::Arc::ptr_eq(&merged, &restored));
    assert_eq!(model.cache_stats().0, merged_builds_0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pending_dialog_game_running_marks_dialog_open() {
    let (mut model, dir) = sample_model();
    assert!(!model.is_dialog_open());
    model.pending_dialog = Some(PendingDialog::GameRunning {
        game_id: "gtfo".into(),
        game_name: "GTFO".into(),
        executable: "GTFO.exe".into(),
        pid: 4242,
    });
    assert!(model.is_dialog_open());
    model.pending_dialog = None;
    assert!(!model.is_dialog_open());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn launch_options_dialog_marks_dialog_open() {
    use rainstaller_core::LaunchMode;

    let (mut model, dir) = sample_model();
    assert!(!model.is_dialog_open());
    model.launch_options_dialog = Some(LaunchOptionsDialogState {
        game_id: "gtfo".into(),
        game_name: "GTFO".into(),
        has_steam_app_id: true,
        steam_managed: Some(false),
        mode: LaunchMode::Direct,
        args_text: String::new(),
        first_run_prompt: true,
        saving: false,
        probe_seq: 1,
    });
    assert!(model.is_dialog_open());
    model.launch_options_dialog = None;
    assert!(!model.is_dialog_open());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_launch_options_blocks_sibling_dialogs_and_clear_dismissible_respects_saving() {
    use rainstaller_core::LaunchMode;

    let (mut model, dir) = sample_model();
    assert!(model.can_open_sibling_dialog(false));

    // Dismissible Launch Options clears via clear_dismissible_launch_options().
    model.launch_options_dialog = Some(LaunchOptionsDialogState {
        game_id: "gtfo".into(),
        game_name: "GTFO".into(),
        has_steam_app_id: true,
        steam_managed: Some(true),
        mode: LaunchMode::Auto,
        args_text: String::new(),
        first_run_prompt: false,
        saving: false,
        probe_seq: 1,
    });
    assert!(!model.can_open_sibling_dialog(true));
    model.clear_dismissible_launch_options();
    assert!(model.launch_options_dialog.is_none());
    assert!(!model.can_open_sibling_dialog(true));
    assert!(model.can_open_sibling_dialog(false));

    // Non-dismissible saving == true Launch Options survives clear and blocks sibling dialogs.
    model.launch_options_dialog = Some(LaunchOptionsDialogState {
        game_id: "gtfo".into(),
        game_name: "GTFO".into(),
        has_steam_app_id: true,
        steam_managed: Some(true),
        mode: LaunchMode::Direct,
        args_text: "--windowed".into(),
        first_run_prompt: false,
        saving: true,
        probe_seq: 2,
    });
    model.clear_dismissible_launch_options();
    assert!(model.launch_options_dialog.is_some());
    model.pending_dialog = Some(PendingDialog::GameRunning {
        game_id: "gtfo".into(),
        game_name: "GTFO".into(),
        executable: "GTFO.exe".into(),
        pid: 4242,
    });
    assert!(!model.can_open_sibling_dialog(true));
    assert!(!model.can_open_sibling_dialog(false));

    // Clearing Launch Options and closing its overlay unblocks the queued sibling dialog.
    model.launch_options_dialog = None;
    assert!(!model.can_open_sibling_dialog(true));
    assert!(model.can_open_sibling_dialog(false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn can_play_game_returns_false_while_launch_options_saving_and_recovers_on_clear() {
    let (mut model, dir) = sample_model();
    let mut ops = OpsModel::new();
    for gid in ["gtfo", "ror2"] {
        model.game_folders.insert(
            gid.into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(format!(r"D:\Games\{gid}"))),
                detected: None,
                override_verified: true,
                config_dir: None,
            },
        );
    }

    assert!(model.can_play_game("gtfo", &ops));
    assert!(model.can_play_game("ror2", &ops));
    assert!(!ops.is_launch_options_saving("gtfo"));

    ops.mark_launch_options_saving("gtfo");
    assert!(ops.is_launch_options_saving("gtfo"));
    assert!(!model.can_play_game("gtfo", &ops));
    assert!(model.can_play_game("ror2", &ops));

    ops.clear_launch_options_saving("gtfo");
    assert!(!ops.is_launch_options_saving("gtfo"));
    assert!(model.can_play_game("gtfo", &ops));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resolve_next_focus_pane_cycles_game_panes_with_and_without_docked_inspector() {
    // Without docked inspector: Sidebar -> Search -> ModList -> Sidebar.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, None, true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::Sidebar), true),
        FocusPane::Search
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::Search), true),
        FocusPane::ModList
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::ModList), true),
        FocusPane::Sidebar
    );

    // Backward without docked inspector: None -> ModList -> Search -> Sidebar -> ModList.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, None, false),
        FocusPane::ModList
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::ModList), false),
        FocusPane::Search
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::Search), false),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::Sidebar), false),
        FocusPane::ModList
    );

    // With docked inspector: Sidebar -> Search -> ModList -> Inspector -> Sidebar.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, true, Some(FocusPane::ModList), true),
        FocusPane::Inspector
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, true, Some(FocusPane::Inspector), true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, true, None, false),
        FocusPane::Inspector
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, true, Some(FocusPane::Sidebar), false),
        FocusPane::Inspector
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, true, Some(FocusPane::Inspector), false),
        FocusPane::ModList
    );
}

#[test]
fn resolve_next_focus_pane_cycles_home_and_settings_and_recovers_from_unknown() {
    // Home: Sidebar <-> Home.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, None, true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, Some(FocusPane::Sidebar), true),
        FocusPane::Home
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, Some(FocusPane::Home), true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, None, false),
        FocusPane::Home
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, Some(FocusPane::Sidebar), false),
        FocusPane::Home
    );
    // Docked inspector flag is ignored outside Game view.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, true, Some(FocusPane::Home), false),
        FocusPane::Sidebar
    );

    // Settings: Sidebar <-> Settings.
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Settings, false, None, true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(
            WorkspaceView::Settings,
            false,
            Some(FocusPane::Sidebar),
            true
        ),
        FocusPane::Settings
    );
    assert_eq!(
        resolve_next_focus_pane(
            WorkspaceView::Settings,
            false,
            Some(FocusPane::Settings),
            true
        ),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Settings, false, None, false),
        FocusPane::Settings
    );

    // Stale/cross-view current pane falls back to first (forward) or last (backward).
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Game, false, Some(FocusPane::Inspector), true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(
            WorkspaceView::Game,
            false,
            Some(FocusPane::Inspector),
            false
        ),
        FocusPane::ModList
    );
    assert_eq!(
        resolve_next_focus_pane(WorkspaceView::Home, false, Some(FocusPane::ModList), true),
        FocusPane::Sidebar
    );
    assert_eq!(
        resolve_next_focus_pane(
            WorkspaceView::Settings,
            false,
            Some(FocusPane::Search),
            false
        ),
        FocusPane::Settings
    );
}
