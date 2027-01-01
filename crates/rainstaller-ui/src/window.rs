mod chrome;
mod game_ops;
mod loadout_ops;
mod mod_ops;
mod navigation;
mod updater_ops;

use std::{collections::HashMap, path::PathBuf, time::Duration};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels, Point, Render,
    Styled, StyledImage as _, Subscription, Task, UniformListScrollHandle, Window,
    component::{
        WindowExt as _,
        dialog::DialogId,
        h_flex,
        input::{InputEvent, InputState},
        v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{
    APP_VERSION, AppError, AppUpdateStatus, Config, CoreEngine, CoreEvent, GameState,
    WindowBounds as CoreWindowBounds, auto_update_enabled_for_build,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    APP_ICON_ASSET_PATH, action_dialog, bridge, caption, controls, game_header, home, inspector,
    launch_options_dialog, loadout_dialog, menus, mod_list, mod_toolbar, motion, platform_win,
    settings, sidebar,
    state::{
        self, APP_KEY_CONTEXT, AppModel, DismissOverlay, FocusNextPane, FocusPrevPane, FocusSearch,
        GameFolderInfo, GlobalShortcutInput, ModListDown, ModListEnd, ModListHome, ModListInspect,
        ModListNavKey, ModListPageDown, ModListPageUp, ModListToggle, ModListUp, ModRowKeyInput,
        OpenContextMenu, OpenHome, OpenSettings, OpsModel, PasteLoadout, PlayActiveGame,
        QuickSearch, RefreshCatalog, SelectGame1, SelectGame2, SelectGame3, SelectGame4,
        SelectGame5, SelectGame6, SelectGame7, SelectGame8, SelectGame9, ToggleSidebar,
        UpdateDialogMode, UpdatedLaunchOutcome, WorkspaceView,
    },
    status_bar,
    theme::{self, BackdropMode, ThemePreference},
    toasts::{Toast, ToastOverlay},
    update_dialog,
};

const AUTO_UPDATE_INITIAL_DELAY: Duration = Duration::from_secs(4);
const AUTO_UPDATE_POLL_INTERVAL: Duration = Duration::from_secs(3600);

pub struct RainstallerWindow {
    pub app: Entity<AppModel>,
    pub ops: Entity<OpsModel>,
    pub search_input: Entity<InputState>,
    pub catalog_url_input: Entity<InputState>,
    pub loadout_code_input: Entity<InputState>,
    pub launch_args_input: Entity<InputState>,
    pub list_scroll: UniformListScrollHandle,
    pub focus_handle: FocusHandle,
    sidebar_pane_focus: FocusHandle,
    sidebar_toggle_focus: FocusHandle,
    home_pane_focus: FocusHandle,
    settings_pane_focus: FocusHandle,
    inspector_overlay_focus: FocusHandle,
    inspector_close_focus: FocusHandle,
    inspector_overlay_active: bool,
    inspector_return_focus: Option<FocusHandle>,
    pub action_dialog_initial_focus: FocusHandle,
    pub update_dialog_initial_focus: FocusHandle,
    home_card_focus: HashMap<String, FocusHandle>,
    pub inspector_files_open: bool,
    inspector_overlay: Option<bool>,
    view_cue: motion::MotionCue,
    home_cards_cue: motion::MotionCue,
    side_nav: sidebar::SideNav,
    side_width: f32,
    sidebar_drag: Option<(Point<Pixels>, f32)>,
    sidebar_save: chrome::SidebarSaveSlot<Task<()>>,
    pub active_dialog_id: Option<DialogId>,
    pub update_dialog_id: Option<DialogId>,
    pub import_loadout_dialog_id: Option<DialogId>,
    pub launch_options_dialog_id: Option<DialogId>,
    launch_options_probe_seq: u64,
    active_context_menu: Option<menus::ActiveContextMenu>,
    toast_overlay: Entity<ToastOverlay>,
    loadout_apply_cancel: Option<CancellationToken>,
    app_update_cancel: Option<CancellationToken>,
    auto_update_stop: CancellationToken,
    _auto_update_guard: DropGuard,
    last_valid_bounds: Option<CoreWindowBounds>,
    bounds_restore_pending: bool,
    bounds_dirty: bool,
    bounds_save_task: Option<Task<()>>,
    last_os_appearance: platform_win::OsAppearanceSnapshot,
    window_handle: AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
    _appearance_task: Option<Task<()>>,
    _event_task: Task<()>,
    _auto_update_task: Task<()>,
}

async fn fetch_game_snapshot(
    engine: &CoreEngine,
    game_id: &str,
    override_path: Option<PathBuf>,
) -> (GameFolderInfo, Option<GameState>, Option<AppError>) {
    let detected = engine.detect_game_folder(game_id).await.ok();
    let override_verified = if override_path.is_some() {
        engine.verify_game_folder(game_id).await.unwrap_or(false)
    } else {
        false
    };
    let mut folder = GameFolderInfo {
        override_path,
        detected,
        override_verified,
        config_dir: None,
    };
    let (state, err) = match engine.get_game_state(game_id).await {
        Ok(state) => (Some(state), None),
        Err(err) => (None, Some(err)),
    };
    if folder.is_verified()
        && let Some(active_dir) = folder.active_path().map(std::path::Path::to_path_buf)
    {
        folder.config_dir = engine
            .resolve_game_config_dir(game_id, active_dir, state.clone())
            .await;
    }
    (folder, state, err)
}

fn cleared_mods_message(count: usize, prefix: &str) -> String {
    let noun = if count == 1 { "record" } else { "records" };
    format!("{prefix} Cleared {count} orphaned mod {noun} from the missing folder.")
}

fn apply_appearance_to_window(
    window: &mut Window,
    theme_pref: ThemePreference,
    requested_backdrop: BackdropMode,
    animations_enabled: bool,
    cx: &mut App,
) -> (BackdropMode, platform_win::OsAppearanceSnapshot) {
    let snapshot = platform_win::read_os_appearance_snapshot();
    let is_dark = theme_pref.resolve_dark(snapshot.system_is_dark);
    let effective = platform_win::window_hwnd(window)
        .map(|hwnd| platform_win::apply_windows_backdrop(hwnd, requested_backdrop, is_dark))
        .unwrap_or(BackdropMode::Solid);
    window.set_background_appearance(effective.window_background());
    theme::apply_fluent_theme_with_reduced(
        is_dark,
        snapshot.accent_argb,
        effective,
        animations_enabled,
        snapshot.prefers_reduced_motion,
        cx,
    );
    (effective, snapshot)
}

pub(crate) fn resolve_startup_restore_actions(
    restored: bool,
    maximized: bool,
    already_maximized: bool,
) -> (bool, bool) {
    let fallback_maximize = !restored && maximized && !already_maximized;
    let bounds_restore_pending = restored || fallback_maximize;
    (fallback_maximize, bounds_restore_pending)
}

impl RainstallerWindow {
    pub fn new(
        engine: CoreEngine,
        initial_config: Config,
        launched_after_update: bool,
        pending_placement: Option<(rainstaller_core::PhysicalRect, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title("Rainstaller");
        let initial_pref = ThemePreference::from(initial_config.theme);
        let initial_backdrop = BackdropMode::from(initial_config.backdrop_mode);
        let initial_anim = initial_config.animations;
        let side_nav = sidebar::SideNav::new(
            !initial_config.sidebar_collapsed,
            initial_config
                .sidebar_width
                .unwrap_or(sidebar::SIDEBAR_DEFAULT),
        );
        let side_width = side_nav.width();
        let initial_url = initial_config.catalog_url.clone();
        let initial_saved_bounds = initial_config.window_bounds;
        let initial_game_folders = initial_config.game_folders.clone();
        let hwnd = platform_win::window_hwnd(window);
        if let Some(hwnd) = hwnd {
            platform_win::apply_window_icons(hwnd);
        }
        let (effective_backdrop, initial_os_appearance) =
            apply_appearance_to_window(window, initial_pref, initial_backdrop, initial_anim, cx);
        let bounds_restore_pending = if let Some((rect, maximized)) = pending_placement {
            let restored = platform_win::restore_window_placement(window, rect, maximized);
            let (fallback_maximize, pending) =
                resolve_startup_restore_actions(restored, maximized, window.is_maximized());
            if fallback_maximize {
                window.zoom_window();
            }
            if pending {
                let restore_view = cx.entity().downgrade();
                window.defer(cx, move |_, cx| {
                    let _ = restore_view.update(cx, |this, _| {
                        this.bounds_restore_pending = false;
                    });
                });
            }
            pending
        } else {
            false
        };

        let app = cx.new(|_| {
            let mut model = AppModel::new(engine.clone());
            model.theme_pref = initial_pref;
            model.animations_enabled = initial_anim;
            model.system_prefers_reduced_motion = initial_os_appearance.prefers_reduced_motion;
            model.requested_backdrop = initial_backdrop;
            model.effective_backdrop = effective_backdrop;
            model.config = initial_config;
            model
        });
        let ops = cx.new(|_| OpsModel::new());
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search mods…"));
        let catalog_url_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("https://…");
            input.set_value(initial_url, window, cx);
            input
        });
        let loadout_code_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Paste RAIN1-… share code"));
        let launch_args_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("--fullscreen --log-file \"game.log\"")
        });
        let list_scroll = UniformListScrollHandle::new();
        let focus_handle = cx.focus_handle();
        let sidebar_pane_focus = cx.focus_handle();
        let sidebar_toggle_focus = cx.focus_handle().tab_stop(true);
        let home_pane_focus = cx.focus_handle();
        let settings_pane_focus = cx.focus_handle();
        let inspector_overlay_focus = cx.focus_handle();
        let inspector_close_focus = cx.focus_handle().tab_stop(true);
        let action_dialog_initial_focus = cx.focus_handle().tab_stop(true);
        let update_dialog_initial_focus = cx.focus_handle().tab_stop(true);
        focus_handle.focus(window, cx);
        let window_handle = window.window_handle();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            this.sync_os_appearance(window, cx);
        }));
        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.on_window_bounds_changed(window, cx);
        }));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            this.on_window_activation_changed(window.is_window_active(), window, cx);
        }));
        let close_view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = close_view.update(cx, |this, cx| {
                this.auto_update_stop.cancel();
                if let Some(token) = this.app_update_cancel.take() {
                    token.cancel();
                }
                if let Some(token) = this.loadout_apply_cancel.take() {
                    token.cancel();
                }
                this.finish_sidebar_drag_for_close();
                this.flush_sidebar_prefs(cx, true);
                this.record_window_bounds(window);
                this.flush_window_bounds(cx, true);
            });
            true
        });
        subscriptions.push(cx.on_focus_lost(window, |this, window, cx| {
            if let Some(target) = window.focus_lost_restore_target(cx) {
                target.focus(window, cx);
            } else if !window.has_active_dialog(cx) {
                this.focus_handle.focus(window, cx);
            }
        }));
        subscriptions.push(cx.observe(&app, |_, _, cx| cx.notify()));
        let mut last_view_state = {
            let model = app.read(cx);
            (model.active_view, model.selected_game_id.clone())
        };
        subscriptions.push(cx.observe_in(&app, window, move |this, app, window, cx| {
            let (pending_open, update_open, loadout_open, launch_opts_open, view_state) = {
                let model = app.read(cx);
                (
                    model.pending_dialog.is_some(),
                    model.update_dialog.is_some(),
                    model.import_loadout_dialog.is_some(),
                    model.launch_options_dialog.is_some(),
                    (model.active_view, model.selected_game_id.clone()),
                )
            };
            if view_state != last_view_state {
                last_view_state = view_state;
                this.close_context_menu(window, cx);
            }
            if pending_open || update_open || loadout_open || launch_opts_open {
                this.close_context_menu(window, cx);
            }
            let needs_pending_sync = pending_open != this.active_dialog_id.is_some();
            let needs_update_sync = update_open != this.update_dialog_id.is_some();
            let needs_loadout_sync = loadout_open != this.import_loadout_dialog_id.is_some();
            let needs_launch_opts_sync =
                launch_opts_open != this.launch_options_dialog_id.is_some();
            if needs_pending_sync
                || needs_update_sync
                || needs_loadout_sync
                || needs_launch_opts_sync
            {
                let entity = cx.entity();
                window.defer(cx, move |window, cx| {
                    // Close outgoing overlays before opening incoming ones so modals never stack.
                    if needs_launch_opts_sync && !launch_opts_open {
                        launch_options_dialog::sync_launch_options_dialog(
                            entity.clone(),
                            window,
                            cx,
                        );
                    }
                    if needs_loadout_sync && !loadout_open {
                        loadout_dialog::sync_import_loadout_dialog(entity.clone(), window, cx);
                    }
                    if needs_update_sync && !update_open {
                        update_dialog::sync_update_dialog(entity.clone(), window, cx);
                    }
                    if needs_pending_sync && !pending_open {
                        action_dialog::sync_pending_dialog(entity.clone(), window, cx);
                    }
                    let allow_sibling_open = !launch_opts_open && {
                        let win = entity.read(cx);
                        win.app
                            .read(cx)
                            .can_open_sibling_dialog(win.launch_options_dialog_id.is_some())
                    };
                    if needs_pending_sync && pending_open && allow_sibling_open {
                        action_dialog::sync_pending_dialog(entity.clone(), window, cx);
                    }
                    if needs_update_sync && update_open && allow_sibling_open {
                        update_dialog::sync_update_dialog(entity.clone(), window, cx);
                    }
                    if needs_loadout_sync && loadout_open && allow_sibling_open {
                        loadout_dialog::sync_import_loadout_dialog(entity.clone(), window, cx);
                    }
                    if needs_launch_opts_sync && launch_opts_open {
                        launch_options_dialog::sync_launch_options_dialog(entity, window, cx);
                    }
                });
            }
        }));
        subscriptions.push(cx.observe(&ops, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe_in(
            &search_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    this.app.update(cx, |app, cx| {
                        if app.search_query != query {
                            app.search_query = query;
                            app.sync_focused_mod_for_active_game();
                            cx.notify();
                        }
                    });
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &catalog_url_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && !this.app.read(cx).catalog_loading
                {
                    let url = input.read(cx).value().to_string();
                    this.save_catalog_url(url, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &loadout_code_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    this.on_loadout_input_changed(value, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &launch_args_input,
            window,
            |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    let value = state.read(cx).value().to_string();
                    this.on_launch_args_input_changed(value, cx);
                }
                InputEvent::PressEnter { .. } => {
                    let action = this
                        .app
                        .read(cx)
                        .launch_options_dialog
                        .as_ref()
                        .and_then(|d| {
                            let ok = launch_options_dialog::can_save_launch_options(d);
                            let can_play = this
                                .app
                                .read(cx)
                                .can_play_game(&d.game_id, this.ops.read(cx));
                            let allow = if d.first_run_prompt {
                                ok && can_play
                            } else {
                                ok
                            };
                            allow.then_some(d.first_run_prompt)
                        });
                    if let Some(launch_after) = action {
                        this.save_launch_options(launch_after, cx);
                    }
                }
                _ => {}
            },
        ));

        let appearance_task = hwnd
            .and_then(|hwnd| platform_win::install_appearance_listener(hwnd, initial_os_appearance))
            .map(|appearance_rx| {
                cx.spawn_in(window, async move |this, cx| {
                    while appearance_rx.recv().await.is_ok() {
                        let alive = this
                            .update_in(cx, |this, window, cx| {
                                this.sync_os_appearance(window, cx);
                            })
                            .is_ok();
                        if !alive {
                            break;
                        }
                    }
                })
            });

        let event_rx = bridge::bridge_core_events(&engine);
        let event_task = cx.spawn(async move |this, cx| {
            while let Ok(ev) = event_rx.recv().await {
                let alive = this
                    .update(cx, |this, cx| match ev {
                        CoreEvent::DownloadProgress(progress) => {
                            this.ops.update(cx, |ops, cx| {
                                ops.apply_download_progress(progress);
                                cx.notify();
                            });
                        }
                        CoreEvent::AppUpdateStatus(status) => {
                            this.apply_app_update_status(status, cx);
                        }
                        CoreEvent::ModOp {
                            game_id,
                            mod_id,
                            stage,
                            percent,
                            message,
                        } => {
                            this.ops.update(cx, |ops, cx| {
                                ops.apply_mod_op(game_id, mod_id, stage, percent, message);
                                cx.notify();
                            });
                        }
                        CoreEvent::LoadoutProgress {
                            game_id,
                            step,
                            total,
                            mod_id: _,
                            stage: _,
                            message,
                        } => {
                            let cancelled = this
                                .loadout_apply_cancel
                                .as_ref()
                                .is_some_and(CancellationToken::is_cancelled);
                            this.app.update(cx, |app, cx| {
                                let Some(dlg) = app.import_loadout_dialog.as_mut() else {
                                    return;
                                };
                                if !dlg.applying || cancelled {
                                    return;
                                }
                                if dlg
                                    .decoded
                                    .as_ref()
                                    .is_some_and(|decoded| decoded.game_id != game_id)
                                {
                                    return;
                                }
                                dlg.progress = Some(state::LoadoutProgressState {
                                    step,
                                    total,
                                    message,
                                });
                                cx.notify();
                            });
                        }
                        CoreEvent::StateChanged { game_id } => {
                            this.reload_game_state(game_id, cx);
                        }
                        CoreEvent::CatalogSource { source } => {
                            this.app.update(cx, |app, cx| {
                                if app.catalog_source != source {
                                    app.catalog_source = source;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });

        let auto_update_stop = CancellationToken::new();
        let auto_update_guard = auto_update_stop.clone().drop_guard();
        let updater_engine = engine.clone();
        let updater_stop = auto_update_stop.clone();
        let auto_update_enabled = auto_update_enabled_for_build(
            cfg!(debug_assertions),
            std::env::var("RAINSTALLER_AUTO_UPDATE").ok().as_deref(),
        );
        let auto_update_task = cx.spawn(async move |this, cx| {
            // 1-2. Load announced_version and consume --updated applied notes before any status events fire.
            let init_engine = updater_engine.clone();
            let init_rx = bridge::spawn_tokio(async move {
                let announced = init_engine.get_updater_announced_version().await;
                let applied = if launched_after_update {
                    init_engine
                        .take_applied_update(APP_VERSION)
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };
                let cached_notes = init_engine.get_cached_release_notes(APP_VERSION).await;
                (announced, applied, cached_notes)
            });
            let Ok((announced, applied, cached_notes)) = init_rx.recv().await else {
                return;
            };
            let alive = this
                .update(cx, |this, cx| {
                    let remembered_notes = applied.clone().or(cached_notes);
                    let show_whats_new = this.app.update(cx, |app, cx| {
                        app.announced_update_version = announced;
                        if remembered_notes.is_some() {
                            app.current_release_notes = remembered_notes;
                        }
                        cx.notify();
                        app.config.show_whats_new
                    });
                    match state::resolve_updated_launch(
                        launched_after_update,
                        applied,
                        APP_VERSION,
                        show_whats_new,
                    ) {
                        UpdatedLaunchOutcome::OpenWhatsNew(applied) => {
                            this.open_update_dialog(
                                UpdateDialogMode::WhatsNew {
                                    applied,
                                    just_updated: true,
                                },
                                cx,
                            );
                        }
                        UpdatedLaunchOutcome::ShowToast(msg) => {
                            this.push_toast(Toast::info(msg), cx);
                        }
                        UpdatedLaunchOutcome::None => {}
                    }
                })
                .is_ok();
            if !alive || updater_stop.is_cancelled() {
                return;
            }

            // 3. Restore and verify any pre-downloaded pending update on startup.
            let restore_engine = updater_engine.clone();
            let restore_rx =
                bridge::spawn_tokio(async move { restore_engine.restore_pending_update().await });
            if let Ok(restored) = restore_rx.recv().await {
                let alive = this
                    .update(cx, |this, cx| {
                        let current_is_idle =
                            matches!(this.app.read(cx).app_update_status, AppUpdateStatus::Idle);
                        if !matches!(restored, AppUpdateStatus::Idle) || current_is_idle {
                            this.apply_app_update_status(restored, cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    return;
                }
            }

            // 4. Periodic background auto-check + optional auto-download loop.
            if !auto_update_enabled {
                return;
            }

            let mut delay = AUTO_UPDATE_INITIAL_DELAY;
            loop {
                let sleep_stop = updater_stop.clone();
                let sleep_rx = bridge::spawn_tokio(async move {
                    tokio::select! {
                        _ = sleep_stop.cancelled() => false,
                        _ = tokio::time::sleep(delay) => true,
                    }
                });
                match sleep_rx.recv().await {
                    Ok(true) => {}
                    _ => break,
                }
                delay = AUTO_UPDATE_POLL_INTERVAL;

                let should_check = this
                    .update(cx, |this, cx| {
                        let app = this.app.read(cx);
                        let busy = this.app_update_cancel.is_some()
                            || matches!(
                                app.app_update_status,
                                AppUpdateStatus::Checking
                                    | AppUpdateStatus::Downloading { .. }
                                    | AppUpdateStatus::Installing
                            );
                        app.config.auto_check_updates && !busy
                    })
                    .unwrap_or(false);

                if !should_check {
                    if this.upgrade().is_none() || updater_stop.is_cancelled() {
                        break;
                    }
                    continue;
                }

                let check_engine = updater_engine.clone();
                let check_token = updater_stop.child_token();
                let check_rx = bridge::spawn_tokio(async move {
                    check_engine.check_for_update(false, check_token).await
                });
                let Ok(res) = check_rx.recv().await else {
                    break;
                };

                let alive = this
                    .update(cx, |this, cx| match res {
                        Ok(status) => {
                            let in_flight = this.app_update_cancel.is_some()
                                || matches!(
                                    this.app.read(cx).app_update_status,
                                    AppUpdateStatus::Downloading { .. }
                                        | AppUpdateStatus::Installing
                                );
                            if !in_flight {
                                let auto_download_info = {
                                    let cfg = &this.app.read(cx).config;
                                    match &status {
                                        AppUpdateStatus::Available(info)
                                            if info.has_update
                                                && cfg.auto_download_updates
                                                && !state::is_update_dismissed(
                                                    cfg.dismissed_update_version.as_deref(),
                                                    &info.latest_version,
                                                ) =>
                                        {
                                            Some(info.clone())
                                        }
                                        _ => None,
                                    }
                                };
                                this.apply_app_update_status(status, cx);
                                if let Some(info) = auto_download_info {
                                    this.start_download_app_update(info, false, cx);
                                }
                            }
                        }
                        Err(AppError::Cancelled) => {
                            this.app.update(cx, |app, cx| {
                                if matches!(app.app_update_status, AppUpdateStatus::Checking) {
                                    app.app_update_status = AppUpdateStatus::Idle;
                                    cx.notify();
                                }
                            });
                        }
                        Err(_) => {
                            // Background checks fail silently without interrupting the user.
                        }
                    })
                    .is_ok();
                if !alive || updater_stop.is_cancelled() {
                    break;
                }
            }
        });

        let window_weak = cx.entity().downgrade();
        let toast_overlay = cx.new(|_| ToastOverlay::new(window_weak));
        let view = Self {
            app,
            ops,
            search_input,
            catalog_url_input,
            loadout_code_input,
            launch_args_input,
            list_scroll,
            focus_handle,
            sidebar_pane_focus,
            sidebar_toggle_focus,
            home_pane_focus,
            settings_pane_focus,
            inspector_overlay_focus,
            inspector_close_focus,
            inspector_overlay_active: false,
            inspector_return_focus: None,
            action_dialog_initial_focus,
            update_dialog_initial_focus,
            home_card_focus: HashMap::new(),
            inspector_files_open: false,
            inspector_overlay: None,
            view_cue: motion::MotionCue::new(),
            home_cards_cue: motion::MotionCue::new(),
            side_nav,
            side_width,
            sidebar_drag: None,
            sidebar_save: chrome::SidebarSaveSlot::default(),
            active_dialog_id: None,
            update_dialog_id: None,
            import_loadout_dialog_id: None,
            launch_options_dialog_id: None,
            launch_options_probe_seq: 0,
            active_context_menu: None,
            toast_overlay,
            loadout_apply_cancel: None,
            app_update_cancel: None,
            auto_update_stop,
            _auto_update_guard: auto_update_guard,
            last_valid_bounds: initial_saved_bounds,
            bounds_restore_pending,
            bounds_dirty: false,
            bounds_save_task: None,
            last_os_appearance: initial_os_appearance,
            window_handle,
            _subscriptions: subscriptions,
            _appearance_task: appearance_task,
            _event_task: event_task,
            _auto_update_task: auto_update_task,
        };

        // Run live startup sequence against CoreEngine on the shared Tokio runtime.
        let startup_engine = engine;
        let startup_rx = bridge::spawn_tokio(async move {
            let fetch = startup_engine
                .fetch_catalog(false, CancellationToken::new())
                .await;
            let meta = startup_engine.get_catalog_meta().await.ok();

            let mut snapshots = Vec::new();
            if let Ok(ref fetch_res) = fetch
                && let Some(ref catalog) = fetch_res.catalog
            {
                for game in &catalog.games {
                    let override_path = initial_game_folders
                        .get(&game.id)
                        .filter(|p| !p.as_os_str().is_empty())
                        .cloned();
                    let snap = fetch_game_snapshot(&startup_engine, &game.id, override_path).await;
                    snapshots.push((game.id.clone(), snap));
                }
            }

            (fetch, meta, snapshots)
        });

        view.app.update(cx, |app, cx| {
            app.catalog_loading = true;
            cx.notify();
        });

        cx.spawn(async move |this, cx| {
            let Ok((fetch, meta, snapshots)) = startup_rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.catalog_loading = false;
                        app.catalog_error =
                            Some("Startup background task terminated unexpectedly.".to_string());
                        cx.notify();
                    });
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.app.update(cx, |app, cx| {
                    app.catalog_loading = false;
                    app.catalog_meta = meta;

                    match fetch {
                        Ok(res) => {
                            app.catalog_source = res.source;
                            app.offline_error = res.offline_error;
                            app.catalog_error = None;
                            if let Some(catalog) = res.catalog {
                                app.apply_catalog(catalog);
                            }
                        }
                        Err(err) => {
                            app.catalog_error = Some(err.to_string());
                        }
                    }

                    for (gid, (folder, state, _err)) in snapshots {
                        app.game_folders.insert(gid.clone(), folder);
                        if let Some(gs) = state {
                            app.set_game_state(gid, gs);
                        }
                    }
                    app.sync_focused_mod_for_active_game();
                    cx.notify();
                });
            });
        })
        .detach();

        view
    }

    fn engine(&self, cx: &App) -> CoreEngine {
        self.app.read(cx).engine.clone()
    }

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::shell_palette(cx);
        let brand = div()
            .size_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .pl(px(14.0))
            .pr(px(4.0))
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        img(APP_ICON_ASSET_PATH)
                            .size(px(20.0))
                            .flex_shrink_0()
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.ink)
                            .child("Rainstaller"),
                    ),
            );

        caption::title_row(brand, window, cx)
    }

    fn render_game_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + Styled + use<> {
        let p = theme::shell_palette(cx);
        let view = cx.entity();
        let (counts, filtered) = {
            let app = self.app.read(cx);
            let counts = app
                .active_game()
                .map(|g| app.counts_for_game(&g.id))
                .unwrap_or_default();
            (
                counts,
                !app.search_query.trim().is_empty() || app.has_active_mod_filters(),
            )
        };
        let content_width = self.content_width(window);
        let header_el = game_header::render_game_header(
            view.clone(),
            &self.app,
            &self.ops,
            counts,
            content_width,
            window,
            cx,
        );
        let toolbar_el = mod_toolbar::render_mod_toolbar(
            view.clone(),
            &self.app,
            &self.search_input,
            counts,
            content_width,
            window,
            cx,
        );
        let list_el = mod_list::render_mod_list(
            view.clone(),
            &self.app,
            &self.ops,
            counts,
            &self.list_scroll,
            window,
            cx,
        );
        let inspector_el = inspector::render_inspector(
            view,
            &self.app,
            &self.ops,
            self.inspector_files_open,
            self.is_inspector_overlay(window),
            &self.inspector_overlay_focus,
            &self.inspector_close_focus,
            window,
            cx,
        );

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .w_full()
            .child(header_el)
            .child(toolbar_el)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .mx(px(16.0))
                    .mb(px(4.0))
                    .flex()
                    // 3px outer accent ring when search or filter facets narrow the list.
                    .when(filtered, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-3.0))
                                .left(px(-3.0))
                                .right(px(-3.0))
                                .bottom(px(-3.0))
                                .rounded(px(11.0))
                                .border(px(3.0))
                                .border_color(p.accent.opacity(0.16)),
                        )
                    })
                    .child(
                        h_flex()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .size_full()
                            .items_stretch()
                            .rounded(theme::RADIUS_SURFACE)
                            .border_1()
                            .border_color(if filtered {
                                p.accent.opacity(0.7)
                            } else {
                                p.stroke
                            })
                            .bg(p.layer)
                            .overflow_hidden()
                            .child(list_el)
                            .when_some(inspector_el, |this, el| this.child(el)),
                    ),
            )
    }

    fn sync_inspector_overlay_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (active_view, inspector_open, has_selected) = {
            let app = self.app.read(cx);
            (app.active_view, app.inspector_open, app.has_selected_mod())
        };
        let inspector_still_open =
            active_view == WorkspaceView::Game && inspector_open && has_selected;
        let now_overlay_open = inspector_still_open && self.is_inspector_overlay(window);
        let dialog_open = self.is_dialog_open(window, cx);

        match inspector::resolve_overlay_focus_transition(
            self.inspector_overlay_active,
            now_overlay_open,
            inspector_still_open,
            dialog_open,
        ) {
            inspector::OverlayFocusTransition::None => {}
            inspector::OverlayFocusTransition::CaptureAndFocusOverlay => {
                self.inspector_overlay_active = true;
                if self.inspector_return_focus.is_none() {
                    let prior = window
                        .focused(cx)
                        .filter(|_| !self.inspector_overlay_focus.contains_focused(window, cx))
                        .unwrap_or_else(|| self.focus_handle.clone());
                    self.inspector_return_focus = Some(prior);
                }
                let entity = cx.entity();
                let overlay_focus = self.inspector_overlay_focus.clone();
                let close_focus = self.inspector_close_focus.clone();
                window.defer(cx, move |window, cx| {
                    let (overlay_active, dialog_tracked) = {
                        let win = entity.read(cx);
                        (
                            win.inspector_overlay_active,
                            win.active_dialog_id.is_some()
                                || win.update_dialog_id.is_some()
                                || win.import_loadout_dialog_id.is_some()
                                || win.launch_options_dialog_id.is_some()
                                || win.app.read(cx).is_dialog_open(),
                        )
                    };
                    let still_overlay =
                        overlay_active && !dialog_tracked && !window.has_active_dialog(cx);
                    if still_overlay && !overlay_focus.contains_focused(window, cx) {
                        close_focus.focus(window, cx);
                    }
                });
            }
            inspector::OverlayFocusTransition::RestoreAndClearReturn => {
                self.inspector_overlay_active = false;
                let return_focus = self.inspector_return_focus.take();
                if self.inspector_overlay_focus.contains_focused(window, cx)
                    || window.focused(cx).is_none()
                {
                    let target = return_focus
                        .filter(|h| h.is_rendered(window))
                        .unwrap_or_else(|| self.focus_handle.clone());
                    target.focus(window, cx);
                }
            }
            inspector::OverlayFocusTransition::ClearReturnOnly => {
                self.inspector_overlay_active = false;
                self.inspector_return_focus = None;
            }
        }
    }

    fn render_home_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let game_ids: Vec<String> = self
            .app
            .read(cx)
            .games()
            .iter()
            .map(|g| g.id.clone())
            .collect();
        home::reconcile_card_focus_handles(&mut self.home_card_focus, &game_ids, || {
            cx.focus_handle().tab_stop(true)
        });
        let view = cx.entity();
        home::render_home(
            view,
            &self.app,
            &self.ops,
            &self.home_pane_focus,
            &self.home_card_focus,
            &self.home_cards_cue,
            window,
            cx,
        )
    }

    fn render_settings_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let view = cx.entity();
        settings::render_settings(
            view,
            &self.app,
            &self.ops,
            &self.catalog_url_input,
            &self.settings_pane_focus,
            window,
            cx,
        )
    }
}

impl Render for RainstallerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sample_side_width(window, cx);
        let content_width = self.content_width(window);
        self.inspector_overlay = Some(inspector::resolve_inspector_overlay_mode(
            self.inspector_overlay,
            content_width,
        ));
        self.sync_inspector_overlay_focus(window, cx);
        let palette = theme::shell_palette(cx);
        let view = cx.entity();
        let active_view = self.app.read(cx).active_view;
        let visible_sidebar_w = self.visible_sidebar_width(window);
        let resizing_sidebar = self.resizing_sidebar();
        let sidebar_el = sidebar::render_sidebar(
            view,
            &self.app,
            &self.ops,
            visible_sidebar_w,
            self.side_nav.expanded(),
            resizing_sidebar,
            &self.sidebar_pane_focus,
            &self.sidebar_toggle_focus,
            window,
            cx,
        );

        let content_body = match active_view {
            WorkspaceView::Home => self.render_home_workspace(window, cx).into_any_element(),
            WorkspaceView::Game => self
                .view_cue
                .apply_slide_fade(
                    self.render_game_workspace(window, cx),
                    Duration::from_millis(motion::BASE_MS),
                    Duration::ZERO,
                    motion::SLIDE_PX,
                    window,
                    cx,
                )
                .into_any_element(),
            WorkspaceView::Settings => self
                .view_cue
                .apply_slide_fade(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .size_full()
                        .child(self.render_settings_workspace(window, cx)),
                    Duration::from_millis(motion::BASE_MS),
                    Duration::ZERO,
                    motion::SLIDE_PX,
                    window,
                    cx,
                )
                .into_any_element(),
        };

        let status_bar_el = status_bar::render_status_bar(cx.entity(), &self.app, window, cx);
        let context_menu_layer = self
            .active_context_menu
            .as_ref()
            .map(|active| menus::render_context_menu_layer(active, window, cx));

        let content_host = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(content_body),
            )
            .child(status_bar_el);

        v_flex()
            .relative()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(APP_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &RefreshCatalog, window, cx| {
                if !this.is_dialog_open(window, cx) && this.active_context_menu.is_none() {
                    this.refresh_catalog(true, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                if !this.is_dialog_open(window, cx) && this.active_context_menu.is_none() {
                    this.open_settings(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if this.is_dialog_open(window, cx) || this.active_context_menu.is_some() {
                    return;
                }
                this.update_view_with_cue(cx, |app| {
                    app.active_view = WorkspaceView::Game;
                });
                this.search_input.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickSearch, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::SlashSearch, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PasteLoadout, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::PasteLoadout, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenHome, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlZero, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PlayActiveGame, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::PlayGame, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame1, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(1), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame2, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(2), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame3, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(3), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame4, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(4), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame5, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(5), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame6, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(6), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame7, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(7), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame8, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(8), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectGame9, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::CtrlDigit(9), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListUp, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Up, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListDown, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Down, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListHome, window, cx| {
                this.dispatch_mod_list_nav_key(ModListNavKey::Home, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListEnd, window, cx| {
                this.dispatch_mod_list_nav_key(ModListNavKey::End, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListPageUp, window, cx| {
                this.dispatch_mod_list_nav_key(ModListNavKey::PageUp, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListPageDown, window, cx| {
                this.dispatch_mod_list_nav_key(ModListNavKey::PageDown, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListToggle, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Space, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListInspect, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Enter, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusNextPane, window, cx| {
                this.dispatch_focus_pane_cycle(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusPrevPane, window, cx| {
                this.dispatch_focus_pane_cycle(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenContextMenu, window, cx| {
                this.dispatch_open_context_menu(window, cx);
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                if this.close_context_menu(window, cx) {
                    return;
                }
                if let Some(id) = this.active_dialog_id.take() {
                    window.close_dialog_by_id(id, cx);
                    controls::ensure_focus_after_dialog_close(&this.focus_handle, window, cx);
                    this.app.update(cx, |app, cx| {
                        app.pending_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                if this.update_dialog_id.is_some() || this.app.read(cx).update_dialog.is_some() {
                    let closable = {
                        let app = this.app.read(cx);
                        app.update_dialog.as_ref().is_none_or(|mode| {
                            update_dialog::is_update_dialog_closable(mode, &app.app_update_status)
                        })
                    };
                    if !closable {
                        return;
                    }
                    if let Some(id) = this.update_dialog_id.take() {
                        window.close_dialog_by_id(id, cx);
                        controls::ensure_focus_after_dialog_close(&this.focus_handle, window, cx);
                    }
                    this.app.update(cx, |app, cx| {
                        app.update_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                if this.import_loadout_dialog_id.is_some()
                    || this.app.read(cx).import_loadout_dialog.is_some()
                {
                    if this.loadout_apply_cancel_active()
                        || this
                            .app
                            .read(cx)
                            .import_loadout_dialog
                            .as_ref()
                            .is_some_and(|d| d.applying)
                    {
                        return;
                    }
                    if let Some(id) = this.import_loadout_dialog_id.take() {
                        window.close_dialog_by_id(id, cx);
                        controls::ensure_focus_after_dialog_close(&this.focus_handle, window, cx);
                    }
                    this.app.update(cx, |app, cx| {
                        app.import_loadout_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                if this.launch_options_dialog_id.is_some()
                    || this.app.read(cx).launch_options_dialog.is_some()
                {
                    if this
                        .app
                        .read(cx)
                        .launch_options_dialog
                        .as_ref()
                        .is_some_and(|d| d.saving)
                    {
                        return;
                    }
                    if let Some(id) = this.launch_options_dialog_id.take() {
                        window.close_dialog_by_id(id, cx);
                        controls::ensure_focus_after_dialog_close(&this.focus_handle, window, cx);
                    }
                    this.app.update(cx, |app, cx| {
                        app.launch_options_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                let (has_pending, inspector_open, active_view) = {
                    let app = this.app.read(cx);
                    (
                        app.pending_dialog.is_some(),
                        app.inspector_open,
                        app.active_view,
                    )
                };
                if has_pending {
                    this.app.update(cx, |app, cx| {
                        app.pending_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                if active_view == WorkspaceView::Game && inspector_open {
                    this.close_inspector(window, cx);
                    return;
                }
                if active_view == WorkspaceView::Settings {
                    if this.catalog_url_input.focus_handle(cx).is_focused(window) {
                        this.focus_handle.focus(window, cx);
                    } else {
                        this.open_home(cx);
                    }
                    return;
                }
                if active_view == WorkspaceView::Home {
                    return;
                }
                if this.search_input.focus_handle(cx).is_focused(window) {
                    if !this.search_input.read(cx).value().is_empty() {
                        this.search_input.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                        });
                    }
                    this.app.update(cx, |app, cx| {
                        if !app.search_query.is_empty() {
                            app.search_query.clear();
                            app.sync_focused_mod_for_active_game();
                            cx.notify();
                        }
                    });
                    this.focus_handle.focus(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                if !this.is_dialog_open(window, cx) && this.active_context_menu.is_none() {
                    this.toggle_sidebar(cx);
                }
            }))
            .bg(palette.chrome_bg)
            .text_color(palette.ink)
            .when(resizing_sidebar, |d| {
                d.child(self.render_sidebar_drag_capture(cx))
            })
            .child(self.render_title_bar(window, cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .child(sidebar_el)
                    .child(content_host),
            )
            // Keep resize cursor steady and suppress hover/selection while dragging.
            .when(resizing_sidebar, |d| {
                d.child(div().absolute().inset_0().occlude().cursor_col_resize())
            })
            .child(self.toast_overlay.clone())
            .when_some(context_menu_layer, |d, el| d.child(el))
    }
}
