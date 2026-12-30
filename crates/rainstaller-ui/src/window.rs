use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, DismissEvent, DispatchPhase,
    Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, PathPromptOptions, Pixels, Point,
    Render, ScrollStrategy, Styled as _, StyledImage as _, Subscription, Task,
    UniformListScrollHandle, Window,
    base::{
        GlobalState,
        motion::{Transition, transition},
    },
    canvas,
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
    APP_VERSION, AppError, AppUpdateStatus, AppliedUpdate, Config, ConfigPatch, CoreEngine,
    CoreEvent, GameState, LaunchOutcome, UpdateInfo, WindowBounds as CoreWindowBounds,
    auto_update_enabled_for_build,
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    APP_ICON_ASSET_PATH, action_dialog, bridge, caption,
    controls::Tone,
    game_header, home, inspector, loadout_dialog, menus, mod_list, mod_toolbar, settings, sidebar,
    state::{
        self, APP_KEY_CONTEXT, AppModel, DismissOverlay, FocusSearch, GameFolderInfo,
        GlobalShortcutAction, GlobalShortcutInput, ModFilter, ModListDown, ModListInspect,
        ModListToggle, ModListUp, ModRowKeyAction, ModRowKeyInput, OpenHome, OpenSettings,
        OpsModel, PendingDialog, PlayActiveGame, QuickSearch, RefreshCatalog, SelectGame1,
        SelectGame2, SelectGame3, SelectGame4, SelectGame5, SelectGame6, SelectGame7, SelectGame8,
        SelectGame9, ToggleSidebar, UpdateDialogMode, UpdatedLaunchOutcome, WorkspaceView,
    },
    status_bar,
    theme::{self, BackdropMode, ThemePreference},
    toasts::{self, Toast, ToastStore},
    update_dialog,
};

const AUTO_UPDATE_INITIAL_DELAY: Duration = Duration::from_secs(4);
const AUTO_UPDATE_POLL_INTERVAL: Duration = Duration::from_secs(3600);
const MIN_SIDEBAR_CONTENT_WIDTH: f32 = 256.0;

#[derive(Clone, Debug)]
enum ErrorIntent {
    General,
    Disable,
    Uninstall { remove_modified_configs: bool },
    Enable,
    FolderSwitch { target_path: Option<PathBuf> },
}

pub struct RainstallerWindow {
    pub app: Entity<AppModel>,
    pub ops: Entity<OpsModel>,
    pub search_input: Entity<InputState>,
    pub catalog_url_input: Entity<InputState>,
    pub loadout_code_input: Entity<InputState>,
    pub list_scroll: UniformListScrollHandle,
    pub focus_handle: FocusHandle,
    pub inspector_files_open: bool,
    inspector_overlay: Option<bool>,
    side_nav: sidebar::SideNav,
    side_width: f32,
    sidebar_drag: Option<(Point<Pixels>, f32)>,
    pub active_dialog_id: Option<DialogId>,
    pub update_dialog_id: Option<DialogId>,
    pub import_loadout_dialog_id: Option<DialogId>,
    active_context_menu: Option<menus::ActiveContextMenu>,
    toasts: ToastStore,
    toast_tick_task: Option<Task<()>>,
    loadout_apply_cancel: Option<CancellationToken>,
    app_update_cancel: Option<CancellationToken>,
    auto_update_stop: CancellationToken,
    _auto_update_guard: DropGuard,
    last_valid_bounds: Option<CoreWindowBounds>,
    bounds_dirty: bool,
    bounds_save_task: Option<Task<()>>,
    window_handle: AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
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
    let folder = GameFolderInfo {
        override_path,
        detected,
        override_verified,
    };
    match engine.get_game_state(game_id).await {
        Ok(state) => (folder, Some(state), None),
        Err(err) => (folder, None, Some(err)),
    }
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
) -> (BackdropMode, bool) {
    let (system_is_dark, accent_argb) = theme::read_windows_appearance();
    let is_dark = theme_pref.resolve_dark(system_is_dark);
    let effective = theme::window_hwnd(window)
        .map(|hwnd| theme::apply_windows_backdrop(hwnd, requested_backdrop, is_dark))
        .unwrap_or(BackdropMode::Solid);
    window.set_background_appearance(effective.window_background());
    let (_, os_reduced) =
        theme::apply_fluent_theme(is_dark, accent_argb, effective, animations_enabled, cx);
    (effective, os_reduced)
}

fn capture_window_bounds(window: &Window) -> CoreWindowBounds {
    let wb = window.window_bounds();
    let rect = wb.get_bounds();
    let maximized = matches!(wb, gpui_kit::WindowBounds::Maximized(_)) || window.is_maximized();
    CoreWindowBounds {
        x: f32::from(rect.origin.x),
        y: f32::from(rect.origin.y),
        width: f32::from(rect.size.width),
        height: f32::from(rect.size.height),
        maximized,
    }
}

impl RainstallerWindow {
    pub fn new(
        engine: CoreEngine,
        initial_config: Config,
        launched_after_update: bool,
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
        let (effective_backdrop, os_reduced) =
            apply_appearance_to_window(window, initial_pref, initial_backdrop, initial_anim, cx);

        let app = cx.new(|_| {
            let mut model = AppModel::new(engine.clone());
            model.theme_pref = initial_pref;
            model.animations_enabled = initial_anim;
            model.system_prefers_reduced_motion = os_reduced;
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
        let list_scroll = UniformListScrollHandle::new();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let window_handle = window.window_handle();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.on_window_bounds_changed(window, cx);
        }));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.close_context_menu(window, cx);
            }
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
            let (pending_open, update_open, loadout_open, view_state) = {
                let model = app.read(cx);
                (
                    model.pending_dialog.is_some(),
                    model.update_dialog.is_some(),
                    model.import_loadout_dialog.is_some(),
                    (model.active_view, model.selected_game_id.clone()),
                )
            };
            if view_state != last_view_state {
                last_view_state = view_state;
                this.close_context_menu(window, cx);
            }
            if pending_open || update_open || loadout_open {
                this.close_context_menu(window, cx);
            }
            let needs_pending_sync = pending_open != this.active_dialog_id.is_some();
            let needs_update_sync = update_open != this.update_dialog_id.is_some();
            let needs_loadout_sync = loadout_open != this.import_loadout_dialog_id.is_some();
            if needs_pending_sync || needs_update_sync || needs_loadout_sync {
                let entity = cx.entity();
                window.defer(cx, move |window, cx| {
                    // Close outgoing overlays before opening incoming ones so modals never stack.
                    if needs_loadout_sync && !loadout_open {
                        loadout_dialog::sync_import_loadout_dialog(entity.clone(), window, cx);
                    }
                    if needs_update_sync && !update_open {
                        update_dialog::sync_update_dialog(entity.clone(), window, cx);
                    }
                    if needs_pending_sync && !pending_open {
                        action_dialog::sync_pending_dialog(entity.clone(), window, cx);
                    }
                    if needs_pending_sync && pending_open {
                        action_dialog::sync_pending_dialog(entity.clone(), window, cx);
                    }
                    if needs_update_sync && update_open {
                        update_dialog::sync_update_dialog(entity.clone(), window, cx);
                    }
                    if needs_loadout_sync && loadout_open {
                        loadout_dialog::sync_import_loadout_dialog(entity, window, cx);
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

        let view = Self {
            app,
            ops,
            search_input,
            catalog_url_input,
            loadout_code_input,
            list_scroll,
            focus_handle,
            inspector_files_open: false,
            inspector_overlay: None,
            side_nav,
            side_width,
            sidebar_drag: None,
            active_dialog_id: None,
            update_dialog_id: None,
            import_loadout_dialog_id: None,
            active_context_menu: None,
            toasts: ToastStore::default(),
            toast_tick_task: None,
            loadout_apply_cancel: None,
            app_update_cancel: None,
            auto_update_stop,
            _auto_update_guard: auto_update_guard,
            last_valid_bounds: initial_saved_bounds,
            bounds_dirty: false,
            bounds_save_task: None,
            window_handle,
            _subscriptions: subscriptions,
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
                            app.game_states.insert(gid, gs);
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

    pub fn push_toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        self.toasts.push(toast, Instant::now());
        self.ensure_toast_tick(cx);
        cx.notify();
    }

    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.toasts.dismiss(id, Instant::now(), cx.reduce_motion()) {
            if !self.toasts.is_empty() {
                self.ensure_toast_tick(cx);
            }
            cx.notify();
        }
    }

    pub fn hover_toast(&mut self, id: u64, hovered: bool, cx: &mut Context<Self>) {
        if self.toasts.set_hovered(id, hovered, Instant::now()) {
            self.ensure_toast_tick(cx);
            cx.notify();
        }
    }

    pub fn is_toast_leaving(&self, id: u64) -> bool {
        self.toasts.is_leaving(id)
    }

    fn ensure_toast_tick(&mut self, cx: &mut Context<Self>) {
        if self.toast_tick_task.is_some() || self.toasts.is_empty() {
            return;
        }
        self.toast_tick_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(toasts::TOAST_TICK_INTERVAL)
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let changed = this.toasts.tick(Instant::now(), cx.reduce_motion());
                        if changed {
                            cx.notify();
                        }
                        if this.toasts.is_empty() {
                            this.toast_tick_task = None;
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn record_window_bounds(&mut self, window: &Window) -> bool {
        let is_minimized = theme::is_window_minimized(window);
        let current = capture_window_bounds(window);
        let next =
            state::next_persisted_window_bounds(self.last_valid_bounds, current, is_minimized);
        if next != self.last_valid_bounds {
            self.last_valid_bounds = next;
            self.bounds_dirty = true;
            true
        } else {
            false
        }
    }

    fn on_window_bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context_menu(window, cx);
        if !self.record_window_bounds(window) {
            return;
        }
        self.bounds_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.flush_window_bounds(cx, false);
            });
        }));
    }

    fn flush_window_bounds(&mut self, cx: &mut Context<Self>, blocking: bool) {
        if !self.bounds_dirty {
            return;
        }
        let Some(bounds) = self.last_valid_bounds else {
            self.bounds_dirty = false;
            return;
        };
        self.bounds_dirty = false;
        self.bounds_save_task = None;
        let engine = self.engine(cx);
        let patch = ConfigPatch {
            window_bounds: Some(bounds),
            ..ConfigPatch::default()
        };
        if blocking {
            let _ = bridge::runtime().block_on(engine.update_settings(patch));
            return;
        }
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(cfg)) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.config.window_bounds = cfg.window_bounds;
                        if app.config != cfg {
                            app.config = cfg;
                            cx.notify();
                        }
                    });
                });
            }
        })
        .detach();
    }

    fn is_dialog_open(&self, window: &mut Window, cx: &mut App) -> bool {
        self.active_dialog_id.is_some()
            || self.update_dialog_id.is_some()
            || self.import_loadout_dialog_id.is_some()
            || self.app.read(cx).is_dialog_open()
            || window.has_active_dialog(cx)
    }

    fn is_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_input.focus_handle(cx).is_focused(window)
            || self.catalog_url_input.focus_handle(cx).is_focused(window)
            || self.loadout_code_input.focus_handle(cx).is_focused(window)
    }

    pub fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<menus::FlyoutItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = menus::normalize_items(items);
        if items.is_empty() {
            self.close_context_menu(window, cx);
            return;
        }
        let previous_focus = self
            .active_context_menu
            .take()
            .and_then(|active| active.previous_focus)
            .or_else(|| window.focused(cx))
            .or_else(|| Some(self.focus_handle.clone()));
        let menu = cx.new(|cx| menus::FlyoutMenu::new(items, cx));
        let dismiss_sub =
            cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
                this.close_context_menu(window, cx);
            });
        let deferred_popover = GlobalState::register_deferred_popover(cx);
        menu.focus_handle(cx).focus(window, cx);
        self.active_context_menu = Some(menus::ActiveContextMenu {
            menu,
            click_position: position,
            previous_focus,
            _dismiss_sub: dismiss_sub,
            _deferred_popover: deferred_popover,
        });
        cx.notify();
    }

    pub fn close_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.active_context_menu.take() else {
            return false;
        };
        if active.menu.focus_handle(cx).contains_focused(window, cx) {
            active
                .previous_focus
                .as_ref()
                .unwrap_or(&self.focus_handle)
                .focus(window, cx);
        }
        cx.notify();
        true
    }

    fn dispatch_global_shortcut(
        &mut self,
        input: GlobalShortcutInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog_open = self.is_dialog_open(window, cx) || self.active_context_menu.is_some();
        let search_focused = self.is_text_input_focused(window, cx);
        let action = {
            let app = self.app.read(cx);
            let ops = self.ops.read(cx);
            let active_game_id = app.active_game().map(|g| g.id.as_str());
            let can_play = active_game_id.is_some_and(|id| app.can_play_game(id, ops));
            state::resolve_global_shortcut(
                input,
                app.active_view,
                search_focused,
                dialog_open,
                app.games(),
                active_game_id,
                can_play,
            )
        };
        match action {
            Some(GlobalShortcutAction::FocusSearch) => {
                self.search_input.focus_handle(cx).focus(window, cx);
            }
            Some(GlobalShortcutAction::OpenHome) => {
                self.open_home(cx);
            }
            Some(GlobalShortcutAction::SelectGame(game_id)) => {
                self.select_game(game_id, window, cx);
            }
            Some(GlobalShortcutAction::PlayGame(game_id)) => {
                self.launch_game(game_id, cx);
            }
            None => {
                cx.propagate();
            }
        }
    }

    fn dispatch_mod_row_key(
        &mut self,
        input: ModRowKeyInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog_open = self.is_dialog_open(window, cx) || self.active_context_menu.is_some();
        let text_input_focused = self.is_text_input_focused(window, cx);
        if matches!(input, ModRowKeyInput::Space | ModRowKeyInput::Enter)
            && !self.focus_handle.is_focused(window)
        {
            cx.propagate();
            return;
        }
        let action = {
            let app = self.app.read(cx);
            let overlay_blocking = state::mod_row_keys_blocked(
                dialog_open,
                app.inspector_open && app.has_selected_mod(),
                self.is_inspector_overlay(window),
            );
            let visible_ids = app.visible_mod_ids_for_active_game();
            state::resolve_mod_row_key(
                input,
                app.active_view,
                text_input_focused,
                overlay_blocking,
                app.keyboard_nav_active,
                &visible_ids,
                app.focused_mod_id.as_deref(),
            )
        };
        match action {
            Some(ModRowKeyAction::MoveFocus { mod_id, index }) => {
                self.app.update(cx, |app, cx| {
                    app.focused_mod_id = Some(mod_id);
                    app.keyboard_nav_active = true;
                    cx.notify();
                });
                self.focus_handle.focus(window, cx);
                self.list_scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
            }
            Some(ModRowKeyAction::ToggleOrInstall(mod_id)) => {
                let target = {
                    let app = self.app.read(cx);
                    let ops = self.ops.read(cx);
                    let gid = app.active_game().map(|g| g.id.clone());
                    gid.and_then(|gid| {
                        if ops.is_game_locked(&gid) {
                            return None;
                        }
                        app.filtered_mods(&gid)
                            .into_iter()
                            .find(|item| item.id == mod_id)
                    })
                };
                if let Some(item) = target {
                    if item.installed.is_some() {
                        if !item.enabled && mod_list::is_blocked(&item) {
                            return;
                        }
                        self.toggle_mod(item.game_id, item.id, !item.enabled, false, cx);
                    } else if !mod_list::is_blocked(&item) {
                        self.install_mod(item.game_id, item.id, cx);
                    }
                }
            }
            Some(ModRowKeyAction::Inspect(mod_id)) => {
                self.open_inspector_for_mod(mod_id, true, cx);
            }
            None => {
                cx.propagate();
            }
        }
    }

    pub fn sync_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (pref, req_backdrop, anim) = {
            let app = self.app.read(cx);
            (
                app.theme_pref,
                app.requested_backdrop,
                app.animations_enabled,
            )
        };
        let (effective, os_reduced) =
            apply_appearance_to_window(window, pref, req_backdrop, anim, cx);
        self.app.update(cx, |app, cx| {
            app.effective_backdrop = effective;
            app.system_prefers_reduced_motion = os_reduced;
            cx.notify();
        });
    }

    pub fn set_animations_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let os_reduced = theme::apply_motion_policy(enabled, cx);
        self.app.update(cx, |app, cx| {
            app.animations_enabled = enabled;
            app.system_prefers_reduced_motion = os_reduced;
            cx.notify();
        });

        let engine = self.engine(cx);
        let patch = ConfigPatch {
            animations: Some(enabled),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(cfg) => {
                    this.app.update(cx, |app, cx| {
                        app.config = cfg;
                        cx.notify();
                    });
                }
                Err(err) => {
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save preference"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn sidebar_limit(window: &Window) -> f32 {
        let viewport_w = f32::from(window.viewport_size().width);
        if viewport_w <= 0.0 {
            sidebar::SIDEBAR_MAX
        } else {
            (viewport_w - MIN_SIDEBAR_CONTENT_WIDTH)
                .clamp(sidebar::SIDEBAR_RAIL, sidebar::SIDEBAR_MAX)
        }
    }

    fn visible_sidebar_width(&self, window: &Window) -> f32 {
        self.side_width.min(Self::sidebar_limit(window))
    }

    fn content_width(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width) - self.visible_sidebar_width(window)).max(0.0)
    }

    fn is_inspector_overlay(&self, window: &Window) -> bool {
        self.inspector_overlay.unwrap_or_else(|| {
            inspector::resolve_inspector_overlay_mode(None, self.content_width(window))
        })
    }

    fn resizing_sidebar(&self) -> bool {
        self.sidebar_drag.is_some()
    }

    fn sample_side_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.side_nav.width();
        let policy = if self.resizing_sidebar() || cx.reduce_motion() {
            Transition::new(Duration::ZERO)
        } else {
            theme::fluent(theme::MOTION_MED_MS, theme::ease_move)
        };
        self.side_width = transition(("sidebar-width", "w"), target, policy, window, cx);
    }

    fn save_sidebar_prefs(&mut self, cx: &mut Context<Self>) {
        let collapsed = !self.side_nav.expanded();
        let expanded_width = self.side_nav.last_expanded();
        let (prev_collapsed, prev_width) = {
            let cfg = &self.app.read(cx).config;
            (cfg.sidebar_collapsed, cfg.sidebar_width)
        };
        let collapsed_changed = collapsed != prev_collapsed;
        let width_changed = self.side_nav.expanded()
            && (prev_width.unwrap_or(sidebar::SIDEBAR_DEFAULT) - expanded_width).abs() > 0.5;
        if !collapsed_changed && !width_changed {
            return;
        }
        let patch = ConfigPatch {
            sidebar_collapsed: collapsed_changed.then_some(collapsed),
            sidebar_width: width_changed.then_some(expanded_width),
            ..ConfigPatch::default()
        };
        self.app.update(cx, |app, _| {
            if let Some(c) = patch.sidebar_collapsed {
                app.config.sidebar_collapsed = c;
            }
            if let Some(w) = patch.sidebar_width {
                app.config.sidebar_width = Some(w);
            }
        });
        let engine = self.engine(cx);
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(cfg)) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.config.sidebar_collapsed = cfg.sidebar_collapsed;
                        app.config.sidebar_width = cfg.sidebar_width;
                        if app.config != cfg {
                            app.config = cfg;
                            cx.notify();
                        }
                    });
                });
            }
        })
        .detach();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_drag = None;
        let expanded = !self.side_nav.expanded();
        self.side_nav.set_expanded(expanded);
        self.save_sidebar_prefs(cx);
        cx.notify();
    }

    pub fn begin_sidebar_drag(
        &mut self,
        origin: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.visible_sidebar_width(window);
        // Interrupt an in-flight collapse/expand slide at its current visual width.
        if (self.side_width - self.side_nav.width()).abs() > f32::EPSILON {
            self.side_nav.drag_to(start);
        }
        self.sidebar_drag = Some((origin, start));
        cx.notify();
    }

    pub fn reset_sidebar_width(&mut self, cx: &mut Context<Self>) {
        self.sidebar_drag = None;
        self.side_nav.reset();
        self.save_sidebar_prefs(cx);
        cx.notify();
    }

    pub fn handle_sidebar_splitter_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "left" => self.side_nav.step(false),
            "right" => self.side_nav.step(true),
            "home" => self.side_nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_MIN),
            "end" => self.side_nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_MAX),
            _ => return false,
        }
        self.sidebar_drag = None;
        self.save_sidebar_prefs(cx);
        cx.notify();
        true
    }

    fn on_sidebar_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_drag.is_some() && event.pressed_button != Some(MouseButton::Left) {
            self.end_sidebar_drag(cx);
            return;
        }
        if let Some((origin, start)) = self.sidebar_drag {
            let width = start + f32::from(event.position.x - origin.x);
            let limit = Self::sidebar_limit(window);
            let before = self.side_nav.width();
            if start >= limit && width >= start {
                self.side_nav.set_expanded(true);
            } else {
                self.side_nav.drag_to(width.min(limit));
            }
            if (self.side_nav.width() - before).abs() > f32::EPSILON {
                cx.notify();
            }
        }
    }

    fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_drag.take().is_some() {
            self.side_nav.finish_drag();
            self.save_sidebar_prefs(cx);
            cx.notify();
        }
    }

    fn render_sidebar_drag_capture(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moving = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moving.update(cx, |this, cx| {
                            this.on_sidebar_mouse_move(event, window, cx);
                        });
                    }
                });
                let ending = owner.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = ending.update(cx, |this, cx| this.end_sidebar_drag(cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    pub fn open_home(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.active_view = WorkspaceView::Home;
            cx.notify();
        });
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.active_view = WorkspaceView::Settings;
            cx.notify();
        });
    }

    pub fn set_filter(&mut self, filter: ModFilter, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            let mut changed = false;
            if app.filter != filter {
                app.filter = filter;
                app.sync_focused_mod_for_active_game();
                changed = true;
            }
            if app.keyboard_nav_active {
                app.keyboard_nav_active = false;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
    }

    pub fn clear_keyboard_nav(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.keyboard_nav_active {
                app.keyboard_nav_active = false;
                cx.notify();
            }
        });
    }

    fn open_inspector_for_mod(
        &mut self,
        mod_id: String,
        keep_keyboard_nav: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.app.read(cx).selected_mod_id.as_deref() != Some(mod_id.as_str());
        if changed {
            self.inspector_files_open = false;
        }
        self.app.update(cx, |app, cx| {
            app.selected_mod_id = Some(mod_id.clone());
            app.focused_mod_id = Some(mod_id);
            if !keep_keyboard_nav {
                app.keyboard_nav_active = false;
            }
            app.inspector_open = true;
            cx.notify();
        });
    }

    pub fn select_mod(&mut self, mod_id: String, cx: &mut Context<Self>) {
        self.open_inspector_for_mod(mod_id, false, cx);
    }

    pub fn select_mod_from_pointer(
        &mut self,
        mod_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.open_inspector_for_mod(mod_id, false, cx);
    }

    pub fn close_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut closed = false;
        self.app.update(cx, |app, cx| {
            if app.inspector_open {
                app.inspector_open = false;
                closed = true;
                cx.notify();
            }
        });
        if closed && !self.is_dialog_open(window, cx) && !self.is_text_input_focused(window, cx) {
            self.focus_handle.focus(window, cx);
        }
    }

    pub fn toggle_inspector_files(&mut self, cx: &mut Context<Self>) {
        self.inspector_files_open = !self.inspector_files_open;
        cx.notify();
    }

    pub fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.filter = ModFilter::All;
            app.search_query.clear();
            app.sync_focused_mod_for_active_game();
            cx.notify();
        });
        if !self.search_input.read(cx).value().is_empty() {
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
        }
    }

    pub fn dismiss_pending_dialog(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.pending_dialog.take().is_some() {
                cx.notify();
            }
        });
    }

    fn engine(&self, cx: &App) -> CoreEngine {
        self.app.read(cx).engine.clone()
    }

    pub fn refresh_catalog(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.app.read(cx).catalog_loading {
            return;
        }
        let engine = self.engine(cx);
        let game_folders = self.app.read(cx).config.game_folders.clone();
        self.app.update(cx, |app, cx| {
            app.catalog_loading = true;
            app.catalog_error = None;
            cx.notify();
        });

        let rx = bridge::spawn_tokio(async move {
            let fetch = engine.fetch_catalog(force, CancellationToken::new()).await;
            let meta = engine.get_catalog_meta().await.ok();
            let mut snapshots = Vec::new();
            if let Ok(ref fetch_res) = fetch
                && let Some(ref catalog) = fetch_res.catalog
            {
                for game in &catalog.games {
                    let override_path = game_folders
                        .get(&game.id)
                        .filter(|p| !p.as_os_str().is_empty())
                        .cloned();
                    let snap = fetch_game_snapshot(&engine, &game.id, override_path).await;
                    snapshots.push((game.id.clone(), snap));
                }
            }
            (fetch, meta, snapshots)
        });

        cx.spawn(async move |this, cx| {
            let Ok((fetch, meta, snapshots)) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.catalog_loading = false;
                        app.catalog_error =
                            Some("Catalog refresh task terminated unexpectedly.".to_string());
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
                            app.game_states.insert(gid, gs);
                        }
                    }
                    app.sync_focused_mod_for_active_game();
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn select_game(&mut self, game_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select_game_with_filter(game_id, ModFilter::All, window, cx);
    }

    pub fn select_game_with_filter(
        &mut self,
        game_id: String,
        filter: ModFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        self.app.update(cx, |app, cx| {
            changed = app.select_game(&game_id, filter);
            cx.notify();
        });
        if changed {
            self.inspector_files_open = false;
        }
        if !self.search_input.read(cx).value().is_empty() {
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
        }
        self.reload_game_state(game_id, cx);
    }

    pub fn pick_game_folder(
        &mut self,
        game_id: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select game installation folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.apply_game_folder_change(game_id, Some(chosen), cx);
            });
        })
        .detach();
    }

    pub fn apply_game_folder_change(
        &mut self,
        game_id: String,
        target_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let Some(path) = target_path else {
            self.reset_game_folder(game_id, cx);
            return;
        };
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let target_for_intent = path.clone();
        let rx = bridge::spawn_tokio(async move {
            let set_res = engine.set_game_folder(&gid, path).await;
            match set_res {
                Ok(cleared_mods) => {
                    let cfg = engine.get_settings().await.ok();
                    let override_path = cfg
                        .as_ref()
                        .and_then(|c| c.game_folders.get(&gid))
                        .filter(|p| !p.as_os_str().is_empty())
                        .cloned();
                    let snap = fetch_game_snapshot(&engine, &gid, override_path).await;
                    Ok((cfg, snap, cleared_mods))
                }
                Err(err) => Err(err),
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok((cfg, (folder, state, _err), cleared_mods)) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(cfg) = cfg {
                            app.config = cfg;
                        }
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        for mod_id in &cleared_mods {
                            app.verify_results
                                .remove(&AppModel::verify_result_key(&game_id, mod_id));
                        }
                        cx.notify();
                    });
                    if !cleared_mods.is_empty() {
                        this.push_toast(
                            Toast::warning(cleared_mods_message(
                                cleared_mods.len(),
                                "Old game folder was missing.",
                            ))
                            .title("Game folder changed"),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    this.handle_app_error(
                        &game_id,
                        None,
                        err,
                        ErrorIntent::FolderSwitch {
                            target_path: Some(target_for_intent),
                        },
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn reset_game_folder(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move {
            let cleared_mods = engine.reset_game_folder(&gid).await?;
            let cfg = engine.get_settings().await.ok();
            let snap = fetch_game_snapshot(&engine, &gid, None).await;
            Ok::<_, AppError>((cfg, snap, cleared_mods))
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok((cfg, (folder, state, _err), cleared_mods)) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(cfg) = cfg {
                            app.config = cfg;
                        }
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        for mod_id in &cleared_mods {
                            app.verify_results
                                .remove(&AppModel::verify_result_key(&game_id, mod_id));
                        }
                        cx.notify();
                    });
                    if !cleared_mods.is_empty() {
                        this.push_toast(
                            Toast::warning(cleared_mods_message(
                                cleared_mods.len(),
                                "Old game folder was missing.",
                            ))
                            .title("Game folder reset"),
                            cx,
                        );
                    }
                }
                Err(err) => {
                    this.handle_app_error(
                        &game_id,
                        None,
                        err,
                        ErrorIntent::FolderSwitch { target_path: None },
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn confirm_folder_switch(
        &mut self,
        game_id: String,
        target_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine(cx);
        self.ops.update(cx, |ops, cx| {
            ops.begin_game_op(&game_id);
            cx.notify();
        });
        let gid = game_id.clone();
        let target_for_intent = target_path.clone();
        let rx = bridge::spawn_tokio(async move {
            let token = CancellationToken::new();
            let mut prev_count = usize::MAX;
            let mut cleared_mods = Vec::new();
            loop {
                let gs = engine.get_game_state(&gid).await?;
                let next_enabled = gs
                    .mods
                    .iter()
                    .find(|(_, m)| m.enabled)
                    .map(|(id, _)| id.clone());
                let enabled_count = gs.mods.values().filter(|m| m.enabled).count();
                let Some(mod_id) = next_enabled else {
                    break;
                };
                if enabled_count >= prev_count {
                    return Err(AppError::Validation {
                        message: format!("Failed to disable mod {mod_id} before switching folder"),
                        details: None,
                    });
                }
                prev_count = enabled_count;
                let disabled = engine
                    .disable_mod(&gid, &mod_id, true, token.clone())
                    .await?;
                if !disabled.is_empty()
                    && !engine
                        .get_game_state(&gid)
                        .await?
                        .mods
                        .contains_key(&mod_id)
                {
                    cleared_mods.extend(disabled);
                }
            }

            let folder_cleared = if let Some(path) = target_path {
                engine.set_game_folder(&gid, path).await?
            } else {
                engine.reset_game_folder(&gid).await?
            };
            cleared_mods.extend(folder_cleared);

            let cfg = engine.get_settings().await.ok();
            let override_path = cfg
                .as_ref()
                .and_then(|c| c.game_folders.get(&gid))
                .filter(|p| !p.as_os_str().is_empty())
                .cloned();
            let snap = fetch_game_snapshot(&engine, &gid, override_path).await;
            Ok::<_, AppError>((cfg, snap, cleared_mods))
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_game_op(&game_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Folder switch task terminated unexpectedly.")
                            .title("Folder change failed"),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_game_op(&game_id);
                    cx.notify();
                });
                match res {
                    Ok((cfg, (folder, state, _err), cleared_mods)) => {
                        this.app.update(cx, |app, cx| {
                            app.pending_dialog = None;
                            if let Some(cfg) = cfg {
                                app.config = cfg;
                            }
                            app.game_folders.insert(game_id.clone(), folder);
                            if let Some(gs) = state {
                                app.game_states.insert(game_id.clone(), gs);
                            }
                            for mod_id in &cleared_mods {
                                app.verify_results
                                    .remove(&AppModel::verify_result_key(&game_id, mod_id));
                            }
                            cx.notify();
                        });
                        if !cleared_mods.is_empty() {
                            this.push_toast(
                                Toast::warning(cleared_mods_message(
                                    cleared_mods.len(),
                                    "Old game folder was missing.",
                                ))
                                .title("Game folder changed"),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        this.app.update(cx, |app, cx| {
                            if app.pending_dialog.take().is_some() {
                                cx.notify();
                            }
                        });
                        this.handle_app_error(
                            &game_id,
                            None,
                            err,
                            ErrorIntent::FolderSwitch {
                                target_path: target_for_intent,
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let rx = bridge::spawn_tokio(async move { engine.open_folder(path).await });
        cx.spawn(async move |this, cx| {
            let Ok(Err(err)) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.push_toast(
                    Toast::error(err.to_string()).title("Failed to open folder"),
                    cx,
                );
            });
        })
        .detach();
    }

    pub fn launch_game(&mut self, game_id: String, cx: &mut Context<Self>) {
        if !self.app.read(cx).can_play_game(&game_id, self.ops.read(cx)) {
            return;
        }
        self.ops.update(cx, |ops, cx| {
            ops.start_launching(&game_id);
            cx.notify();
        });
        let (engine, game_name, override_path) = {
            let app = self.app.read(cx);
            let name = app
                .games()
                .iter()
                .find(|g| g.id == game_id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| game_id.clone());
            let override_path = app.folder_info(&game_id).override_path;
            (app.engine.clone(), name, override_path)
        };
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move {
            let res = engine.launch_game(&gid).await;
            let refreshed = if matches!(res, Err(AppError::GameExeMissing { .. })) {
                Some(fetch_game_snapshot(&engine, &gid, override_path).await)
            } else {
                None
            };
            (res, refreshed)
        });
        cx.spawn(async move |this, cx| {
            let Ok((res, refreshed)) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_launching(&game_id);
                        cx.notify();
                    });
                });
                return;
            };
            let succeeded = res.is_ok();
            let _ = this.update(cx, |this, cx| {
                if let Some((folder, state, _)) = refreshed {
                    this.app.update(cx, |app, cx| {
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        cx.notify();
                    });
                }
                match res {
                    Ok(LaunchOutcome::DirectExe) => {
                        this.push_toast(Toast::info(format!("Launching {game_name}…")), cx);
                    }
                    Ok(LaunchOutcome::SteamFallback) => {
                        this.push_toast(
                            Toast::info(format!("Launching {game_name} via Steam…")),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.ops.update(cx, |ops, cx| {
                            ops.finish_launching(&game_id);
                            cx.notify();
                        });
                        this.push_toast(
                            Toast::error(err.to_string())
                                .title(format!("Failed to launch {game_name}")),
                            cx,
                        );
                    }
                }
            });
            if succeeded {
                cx.background_executor()
                    .timer(Duration::from_millis(2500))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_launching(&game_id);
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    pub fn disable_all_mods(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        self.ops.update(cx, |ops, cx| {
            ops.begin_game_op(&game_id);
            cx.notify();
        });
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move {
            let ids = engine.disable_all_mods(&gid).await?;
            let cleared_orphans = !ids.is_empty()
                && engine
                    .get_game_state(&gid)
                    .await
                    .is_ok_and(|gs| ids.iter().any(|id| !gs.mods.contains_key(id)));
            Ok::<_, AppError>((ids, cleared_orphans))
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_game_op(&game_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Disable all task terminated unexpectedly.")
                            .title("Disable all failed"),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_game_op(&game_id);
                    cx.notify();
                });
                match res {
                    Ok((ids, cleared_orphans)) => {
                        if cleared_orphans {
                            this.app.update(cx, |app, cx| {
                                for id in &ids {
                                    app.verify_results
                                        .remove(&AppModel::verify_result_key(&game_id, id));
                                }
                                cx.notify();
                            });
                            this.push_toast(
                                Toast::warning(cleared_mods_message(
                                    ids.len(),
                                    "Game folder was missing.",
                                ))
                                .title("Orphaned mods cleared"),
                                cx,
                            );
                        } else if !ids.is_empty() {
                            let noun = if ids.len() == 1 { "mod" } else { "mods" };
                            this.push_toast(
                                Toast::success(format!("Disabled {} {noun}.", ids.len()))
                                    .title("Vanilla mode enabled"),
                                cx,
                            );
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(&game_id, None, err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn restore_vanilla_snapshot(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        self.ops.update(cx, |ops, cx| {
            ops.begin_game_op(&game_id);
            cx.notify();
        });
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.restore_vanilla_snapshot(&gid).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_game_op(&game_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Restore task terminated unexpectedly.")
                            .title("Restore failed"),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_game_op(&game_id);
                    cx.notify();
                });
                match res {
                    Ok(ids) => {
                        if !ids.is_empty() {
                            let noun = if ids.len() == 1 { "mod" } else { "mods" };
                            this.push_toast(
                                Toast::success(format!("Restored {} {noun}.", ids.len()))
                                    .title("Mods restored"),
                                cx,
                            );
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.reload_game_state(game_id.clone(), cx);
                        this.handle_app_error(&game_id, None, err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn install_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), "downloading", "Starting…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.install_mod(&gid, &mid, token).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Install task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok(install_res) => {
                        if !install_res.notices.is_empty() {
                            let mod_name = this.app.read(cx).mod_display_name(&game_id, &mod_id);
                            this.app.update(cx, |app, cx| {
                                app.pending_dialog = Some(PendingDialog::UnmanagedNotice {
                                    title: format!("Installed {mod_name}"),
                                    notices: install_res.notices,
                                });
                                cx.notify();
                            });
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(
                            &game_id,
                            Some(&mod_id),
                            err,
                            ErrorIntent::General,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn toggle_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        enable: bool,
        cascade: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let stage = if enable { "enabling" } else { "disabling" };
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), stage, "Working…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move {
            if enable {
                let ids = engine.enable_mod(&gid, &mid, cascade, token).await?;
                Ok::<_, AppError>((ids, false))
            } else {
                let ids = engine.disable_mod(&gid, &mid, cascade, token).await?;
                let cleared_orphans = !ids.is_empty()
                    && engine
                        .get_game_state(&gid)
                        .await
                        .is_ok_and(|gs| !gs.mods.contains_key(&mid));
                Ok::<_, AppError>((ids, cleared_orphans))
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Toggle task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok((ids, cleared_orphans)) => {
                        if cleared_orphans {
                            this.app.update(cx, |app, cx| {
                                for id in &ids {
                                    app.verify_results
                                        .remove(&AppModel::verify_result_key(&game_id, id));
                                }
                                cx.notify();
                            });
                            this.push_toast(
                                Toast::warning(cleared_mods_message(
                                    ids.len(),
                                    "Game folder was missing.",
                                ))
                                .title("Orphaned mod cleared"),
                                cx,
                            );
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        let intent = if enable {
                            ErrorIntent::Enable
                        } else {
                            ErrorIntent::Disable
                        };
                        this.handle_app_error(&game_id, Some(&mod_id), err, intent, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn update_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), "updating", "Updating…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.update_mod(&gid, &mid, token).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Update task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok(()) => {
                        let key = AppModel::verify_result_key(&game_id, &mod_id);
                        this.app.update(cx, |app, cx| {
                            app.verify_results.remove(&key);
                            cx.notify();
                        });
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(
                            &game_id,
                            Some(&mod_id),
                            err,
                            ErrorIntent::General,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn update_all(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_update_all(&game_id);
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.update_all(&gid, token).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_update_all(&game_id);
                        cx.notify();
                    });
                    this.app.update(cx, |app, cx| {
                        if app.clear_verify_results_for_game(&game_id) {
                            cx.notify();
                        }
                    });
                    this.reload_game_state(game_id, cx);
                    this.push_toast(
                        Toast::error("Update All task terminated unexpectedly.")
                            .title("Update All failed"),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_update_all(&game_id);
                    cx.notify();
                });
                this.app.update(cx, |app, cx| {
                    if app.clear_verify_results_for_game(&game_id) {
                        cx.notify();
                    }
                });
                match res {
                    Ok(summary) => {
                        if summary.cancelled {
                            let msg = match summary.updated.len() {
                                0 => "Update All cancelled.".to_string(),
                                1 => "Updated 1 mod before cancelling.".to_string(),
                                n => format!("Updated {n} mods before cancelling."),
                            };
                            this.push_toast(Toast::info(msg), cx);
                        } else if summary.failed.is_empty() {
                            let count = summary.updated.len();
                            if count > 0 {
                                let msg = if count == 1 {
                                    "Updated 1 mod.".to_string()
                                } else {
                                    format!("Updated {count} mods.")
                                };
                                this.push_toast(Toast::success(msg).title("Updates complete"), cx);
                            }
                        } else {
                            let failed_list: Vec<String> = summary
                                .failed
                                .iter()
                                .map(|(id, err)| format!("{id}: {err}"))
                                .collect();
                            this.push_toast(
                                Toast::warning(failed_list.join("; ")).title(format!(
                                    "Updated {}, {} failed",
                                    summary.updated.len(),
                                    summary.failed.len()
                                )),
                                cx,
                            );
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.reload_game_state(game_id.clone(), cx);
                        this.handle_app_error(&game_id, None, err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn cancel_update_all(&mut self, game_id: String, cx: &mut Context<Self>) {
        self.ops.update(cx, |ops, cx| {
            if ops.cancel_update_all(&game_id) {
                cx.notify();
            }
        });
    }

    pub fn request_uninstall_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move {
            engine
                .verify_mod_integrity(&gid, &mid, CancellationToken::new())
                .await
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(verify) => {
                    let mod_name = this.app.read(cx).mod_display_name(&game_id, &mod_id);
                    let key = AppModel::verify_result_key(&game_id, &mod_id);
                    this.app.update(cx, |app, cx| {
                        app.verify_results.insert(key, verify.clone());
                        app.pending_dialog = Some(PendingDialog::UninstallConfirm {
                            game_id,
                            mod_id,
                            mod_name,
                            modified_configs: verify.modified_configs,
                            remove_modified_configs: false,
                        });
                        cx.notify();
                    });
                }
                Err(err) => {
                    this.handle_app_error(&game_id, Some(&mod_id), err, ErrorIntent::General, cx);
                }
            });
        })
        .detach();
    }

    pub fn confirm_uninstall_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        cascade: bool,
        remove_modified_configs: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(
                game_id.clone(),
                mod_id.clone(),
                "uninstalling",
                "Uninstalling…",
            );
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move {
            engine
                .uninstall_mod(&gid, &mid, cascade, remove_modified_configs, token)
                .await
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Uninstall task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok(removed_ids) => {
                        let selected_removed = this.app.update(cx, |app, cx| {
                            let mut removed_selected =
                                app.selected_mod_id.as_deref() == Some(mod_id.as_str());
                            let root_key = AppModel::verify_result_key(&game_id, &mod_id);
                            app.verify_results.remove(&root_key);
                            for removed_id in &removed_ids {
                                let key = AppModel::verify_result_key(&game_id, removed_id);
                                app.verify_results.remove(&key);
                                if app.selected_mod_id.as_deref() == Some(removed_id.as_str()) {
                                    removed_selected = true;
                                }
                            }
                            if removed_selected {
                                app.selected_mod_id = None;
                                app.inspector_open = false;
                            }
                            cx.notify();
                            removed_selected
                        });
                        if selected_removed {
                            this.inspector_files_open = false;
                        }
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(
                            &game_id,
                            Some(&mod_id),
                            err,
                            ErrorIntent::Uninstall {
                                remove_modified_configs,
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn verify_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), "verifying", "Verifying…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx =
            bridge::spawn_tokio(
                async move { engine.verify_mod_integrity(&gid, &mid, token).await },
            );

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Verify task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok(verify) => {
                        let key = AppModel::verify_result_key(&game_id, &mod_id);
                        let ok = verify.ok && !verify.missing_payload;
                        this.app.update(cx, |app, cx| {
                            app.verify_results.insert(key, verify);
                            cx.notify();
                        });
                        if ok {
                            this.push_toast(
                                Toast::success("All installed files match expected state.")
                                    .title("Integrity verified"),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        this.handle_app_error(
                            &game_id,
                            Some(&mod_id),
                            err,
                            ErrorIntent::General,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn repair_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
        if self.ops.read(cx).is_game_locked(&game_id) {
            return;
        }
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), "repairing", "Repairing…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.repair_mod(&gid, &mid, token).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    this.push_toast(
                        Toast::error("Repair task terminated unexpectedly.")
                            .title(format!("Operation failed ({mod_id})")),
                        cx,
                    );
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.finish_op(&mod_id);
                    cx.notify();
                });
                match res {
                    Ok(()) => {
                        let key = AppModel::verify_result_key(&game_id, &mod_id);
                        this.app.update(cx, |app, cx| {
                            app.verify_results.remove(&key);
                            cx.notify();
                        });
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(
                            &game_id,
                            Some(&mod_id),
                            err,
                            ErrorIntent::General,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub fn cancel_mod_op(&mut self, mod_id: String, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        engine.cancel_operation(&mod_id);
        self.ops.update(cx, |ops, cx| {
            ops.cancel_local(&mod_id);
            cx.notify();
        });
    }

    fn patch_updater_config(&mut self, patch: ConfigPatch, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(cfg) => {
                    this.app.update(cx, |app, cx| {
                        app.config = cfg;
                        cx.notify();
                    });
                }
                Err(err) => {
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save preference"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn set_auto_check_updates(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.config.auto_check_updates = enabled;
            cx.notify();
        });
        self.patch_updater_config(
            ConfigPatch {
                auto_check_updates: Some(enabled),
                ..ConfigPatch::default()
            },
            cx,
        );
    }

    pub fn set_auto_download_updates(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.config.auto_download_updates = enabled;
            cx.notify();
        });
        self.patch_updater_config(
            ConfigPatch {
                auto_download_updates: Some(enabled),
                ..ConfigPatch::default()
            },
            cx,
        );
    }

    pub fn set_show_whats_new(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.config.show_whats_new = enabled;
            cx.notify();
        });
        self.patch_updater_config(
            ConfigPatch {
                show_whats_new: Some(enabled),
                ..ConfigPatch::default()
            },
            cx,
        );
    }

    pub fn open_update_dialog(&mut self, mode: UpdateDialogMode, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.update_dialog = Some(mode);
            cx.notify();
        });
    }

    pub fn open_whats_new_dialog(&mut self, cx: &mut Context<Self>) {
        let applied = self
            .app
            .read(cx)
            .current_release_notes
            .clone()
            .unwrap_or_else(|| AppliedUpdate {
                version: APP_VERSION.to_string(),
                notes: String::new(),
                published_at: None,
            });
        self.open_update_dialog(
            UpdateDialogMode::WhatsNew {
                applied,
                just_updated: false,
            },
            cx,
        );
    }

    pub fn copy_app_version(&mut self, cx: &mut Context<Self>) {
        let ver = status_bar::format_version_pill(APP_VERSION);
        cx.write_to_clipboard(ClipboardItem::new_string(ver.clone()));
        self.push_toast(Toast::success(format!("Copied {ver}")), cx);
    }

    pub fn copy_game_loadout(&mut self, game_id: String, cx: &mut Context<Self>) {
        let result = {
            let app = self.app.read(cx);
            let game_name = app
                .games()
                .iter()
                .find(|g| g.id == game_id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| game_id.clone());
            match app.catalog.as_ref() {
                Some(cat) => {
                    let default_gs = GameState::default();
                    let gs = app.game_states.get(&game_id).unwrap_or(&default_gs);
                    rainstaller_core::export_game_loadout(cat, gs, &game_id)
                        .map(|res| (game_name, res))
                        .map_err(|err| err.to_string())
                }
                None => Err("Catalog is not loaded yet.".to_string()),
            }
        };
        match result {
            Ok((game_name, res)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(res.code.clone()));
                self.push_toast(
                    Toast::success(state::copy_loadout_toast_message(&game_name, &res)),
                    cx,
                );
            }
            Err(msg) => {
                self.push_toast(Toast::warning(msg), cx);
            }
        }
    }

    pub(crate) fn loadout_apply_cancel_active(&self) -> bool {
        self.loadout_apply_cancel.is_some()
    }

    pub fn open_import_loadout_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some() {
            return;
        }
        self.loadout_code_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.app.update(cx, |app, cx| {
            app.import_loadout_dialog = Some(state::ImportLoadoutState::default());
            cx.notify();
        });
        if let Some(id) = self.import_loadout_dialog_id {
            let input = self.loadout_code_input.clone();
            let this_entity = cx.entity();
            window.defer(cx, move |window, cx| {
                let still_open = {
                    let win = this_entity.read(cx);
                    win.import_loadout_dialog_id == Some(id)
                        && win.app.read(cx).import_loadout_dialog.is_some()
                };
                if still_open {
                    input.focus_handle(cx).focus(window, cx);
                }
            });
        }
    }

    pub fn dismiss_import_loadout_dialog(&mut self, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some()
            || self
                .app
                .read(cx)
                .import_loadout_dialog
                .as_ref()
                .is_some_and(|d| d.applying)
        {
            return;
        }
        self.app.update(cx, |app, cx| {
            if app.import_loadout_dialog.take().is_some() {
                cx.notify();
            }
        });
    }

    pub fn on_loadout_input_changed(&mut self, value: String, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some() {
            return;
        }
        self.app.update(cx, |app, cx| {
            let Some(dlg) = app.import_loadout_dialog.as_mut() else {
                return;
            };
            if dlg.applying {
                return;
            }
            if dlg.input_text == value
                && (dlg.decoded.is_some() || dlg.decode_error.is_some() || value.trim().is_empty())
            {
                return;
            }
            dlg.input_text = value.clone();
            dlg.apply_feedback = None;
            if value.trim().is_empty() {
                dlg.decoded = None;
                dlg.decode_error = None;
            } else {
                match rainstaller_core::decode_loadout(&value) {
                    Ok(code) => {
                        dlg.decoded = Some(code);
                        dlg.decode_error = None;
                    }
                    Err(err) => {
                        dlg.decoded = None;
                        dlg.decode_error = Some(loadout_dialog::friendly_decode_error(&err));
                    }
                }
            }
            cx.notify();
        });
    }

    pub fn paste_loadout_from_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some()
            || self
                .app
                .read(cx)
                .import_loadout_dialog
                .as_ref()
                .is_some_and(|d| d.applying)
        {
            return;
        }
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        if let Some(text) = text
            && !text.trim().is_empty()
        {
            self.loadout_code_input.update(cx, |input, cx| {
                input.set_value(text.clone(), window, cx);
            });
            self.on_loadout_input_changed(text, cx);
        } else {
            let has_decoded = self
                .app
                .read(cx)
                .import_loadout_dialog
                .as_ref()
                .is_some_and(|d| d.decoded.is_some());
            if has_decoded {
                self.push_toast(
                    Toast::warning("Clipboard does not contain a loadout code."),
                    cx,
                );
            } else {
                self.app.update(cx, |app, cx| {
                    if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                        dlg.decoded = None;
                        dlg.apply_feedback = None;
                        dlg.decode_error = Some(
                            "Clipboard does not contain a loadout code. Copy a RAIN1-… code and try again."
                                .to_string(),
                        );
                        cx.notify();
                    }
                });
            }
        }
    }

    pub fn set_loadout_keep_extra(&mut self, keep_extra: bool, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some() {
            return;
        }
        self.app.update(cx, |app, cx| {
            let Some(dlg) = app.import_loadout_dialog.as_mut() else {
                return;
            };
            if dlg.applying {
                return;
            }
            dlg.keep_extra_mods = keep_extra;
            dlg.apply_feedback = None;
            cx.notify();
        });
    }

    pub fn apply_import_loadout(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.loadout_apply_cancel.is_some() {
            return;
        }
        let Some((plan, game_name)) = ({
            let app = self.app.read(cx);
            let ops = self.ops.read(cx);
            let dlg = app.import_loadout_dialog.as_ref();
            let decoded = dlg.and_then(|d| d.decoded.as_ref());
            let keep_extra = dlg.is_some_and(|d| d.keep_extra_mods);
            match (decoded, app.catalog.as_ref()) {
                (Some(code), Some(catalog)) => {
                    let plan_state = loadout_dialog::build_state_for_plan(app, &code.game_id);
                    let plan =
                        rainstaller_core::plan_loadout(code, catalog, &plan_state, keep_extra);
                    let folder_ok = app.folder_info(&plan.game_id).is_verified();
                    let busy =
                        ops.has_active_game_op(&plan.game_id) || ops.is_launching(&plan.game_id);
                    if plan.can_apply() && folder_ok && !busy {
                        let name = catalog
                            .games
                            .iter()
                            .find(|g| g.id == plan.game_id)
                            .map(|g| g.name.clone())
                            .unwrap_or_else(|| plan.game_id.clone());
                        Some((plan, name))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }) else {
            return;
        };

        let target_game_id = plan.game_id.clone();
        let total = plan.total_steps();
        let token = CancellationToken::new();
        self.loadout_apply_cancel = Some(token.clone());
        self.ops.update(cx, |ops, cx| {
            ops.begin_game_op(&target_game_id);
            cx.notify();
        });
        self.app.update(cx, |app, cx| {
            if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                dlg.applying = true;
                dlg.apply_feedback = None;
                dlg.progress = Some(state::LoadoutProgressState {
                    step: 0,
                    total,
                    message: "Preparing loadout…".to_string(),
                });
                cx.notify();
            }
        });

        let engine = self.engine(cx);
        let plan_for_bg = plan;
        let window_handle = self.window_handle;
        let rx =
            bridge::spawn_tokio(async move { engine.apply_loadout(&plan_for_bg, token).await });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.loadout_apply_cancel = None;
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_game_op(&target_game_id);
                        cx.notify();
                    });
                    this.reload_game_state(target_game_id, cx);
                    this.app.update(cx, |app, cx| {
                        if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                            dlg.applying = false;
                            dlg.progress = None;
                            dlg.apply_feedback = Some(state::LoadoutApplyFeedback::Error(
                                "Loadout apply stopped unexpectedly. Review your mod list and try again."
                                    .to_string(),
                            ));
                            cx.notify();
                        }
                    });
                });
                return;
            };

            let mut need_select = false;
            let switch_game_id = target_game_id.clone();
            let _ = this.update(cx, |this, cx| {
                this.loadout_apply_cancel = None;
                this.ops.update(cx, |ops, cx| {
                    ops.finish_game_op(&target_game_id);
                    cx.notify();
                });
                match result {
                    Ok(res) => {
                        let toast_msg = loadout_dialog::format_apply_loadout_toast(&game_name, &res);
                        let notices = res.notices;
                        need_select = this.app.update(cx, |app, cx| {
                            app.import_loadout_dialog = None;
                            if !notices.is_empty() {
                                app.pending_dialog = Some(PendingDialog::UnmanagedNotice {
                                    title: format!("Applied {game_name} loadout"),
                                    notices,
                                });
                            }
                            let switch = app.active_view != WorkspaceView::Game
                                || app.selected_game_id.as_deref() != Some(target_game_id.as_str());
                            cx.notify();
                            switch
                        });
                        if !need_select {
                            this.reload_game_state(target_game_id.clone(), cx);
                        }
                        this.push_toast(Toast::success(toast_msg), cx);
                    }
                    Err(AppError::Cancelled) => {
                        this.reload_game_state(target_game_id, cx);
                        this.app.update(cx, |app, cx| {
                            if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                                dlg.applying = false;
                                dlg.progress = None;
                                dlg.apply_feedback = Some(state::LoadoutApplyFeedback::Cancelled(
                                    "Loadout apply cancelled. Any completed steps were kept — apply again to finish."
                                        .to_string(),
                                ));
                                cx.notify();
                            }
                        });
                    }
                    Err(err) => {
                        this.reload_game_state(target_game_id, cx);
                        this.app.update(cx, |app, cx| {
                            if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                                dlg.applying = false;
                                dlg.progress = None;
                                dlg.apply_feedback = Some(state::LoadoutApplyFeedback::Error(
                                    err.to_string(),
                                ));
                                cx.notify();
                            }
                        });
                    }
                }
            });

            if need_select {
                let this_for_switch = this.clone();
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = this_for_switch.update(cx, |this, cx| {
                        this.select_game(switch_game_id, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    pub fn cancel_import_loadout(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.loadout_apply_cancel.as_ref() else {
            return;
        };
        token.cancel();
        self.app.update(cx, |app, cx| {
            if let Some(dlg) = app.import_loadout_dialog.as_mut() {
                if let Some(progress) = dlg.progress.as_mut() {
                    progress.message = "Cancelling…".to_string();
                } else {
                    dlg.progress = Some(state::LoadoutProgressState {
                        step: 0,
                        total: 0,
                        message: "Cancelling…".to_string(),
                    });
                }
                cx.notify();
            }
        });
    }

    pub fn close_update_dialog(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.update_dialog.take().is_some() {
                cx.notify();
            }
        });
    }

    pub fn dismiss_update_version(&mut self, version: String, cx: &mut Context<Self>) {
        let normalized = state::normalize_version_tag(&version).to_string();
        if normalized.is_empty() {
            self.close_update_dialog(cx);
            return;
        }
        self.app.update(cx, |app, cx| {
            app.config.dismissed_update_version = Some(normalized.clone());
            app.update_dialog = None;
            cx.notify();
        });
        self.patch_updater_config(
            ConfigPatch {
                dismissed_update_version: Some(Some(normalized)),
                ..ConfigPatch::default()
            },
            cx,
        );
    }

    fn apply_app_update_status(&mut self, status: AppUpdateStatus, cx: &mut Context<Self>) {
        let refresh_notes = matches!(status, AppUpdateStatus::UpToDate { .. })
            && self.app.read(cx).current_release_notes.is_none();
        let announce = self.app.update(cx, |app, cx| {
            if !state::should_apply_incoming_update_status(&app.app_update_status, &status) {
                return None;
            }
            let is_ready = matches!(status, AppUpdateStatus::Ready(_));
            let announce_ver = state::should_announce_update(
                &status,
                app.config.auto_download_updates,
                app.config.dismissed_update_version.as_deref(),
                app.announced_update_version.as_deref(),
            );
            app.app_update_status = status;
            if let Some(ref ver) = announce_ver {
                app.announced_update_version = Some(ver.clone());
            }
            cx.notify();
            announce_ver.map(|ver| (ver, is_ready))
        });

        if refresh_notes {
            let engine = self.engine(cx);
            let rx =
                bridge::spawn_tokio(
                    async move { engine.get_cached_release_notes(APP_VERSION).await },
                );
            cx.spawn(async move |this, cx| {
                let Ok(Some(notes)) = rx.recv().await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.current_release_notes = Some(notes.clone());
                        if let Some(UpdateDialogMode::WhatsNew {
                            applied,
                            just_updated: false,
                        }) = app.update_dialog.as_mut()
                            && applied.notes.trim().is_empty()
                        {
                            *applied = notes;
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
        }

        if let Some((ver, is_ready)) = announce {
            let engine = self.engine(cx);
            let persist_ver = ver.clone();
            let _ = bridge::spawn_tokio(async move {
                let _ = engine.mark_update_announced(&persist_ver).await;
            });

            let (title, message) = if is_ready {
                (
                    "Update ready",
                    format!("Rainstaller v{ver} is ready to install."),
                )
            } else {
                (
                    "Update available",
                    format!("Rainstaller v{ver} is available."),
                )
            };
            self.push_toast(
                Toast::info(message)
                    .title(title)
                    .dedup_key("app-update")
                    .duration(Duration::from_secs(8))
                    .action("View", Tone::Accent, |win, _window, cx| {
                        win.open_update_dialog(UpdateDialogMode::Update, cx);
                    }),
                cx,
            );
        }
    }

    pub fn check_for_update(&mut self, cx: &mut Context<Self>) {
        let busy = self.app_update_cancel.is_some()
            || matches!(
                self.app.read(cx).app_update_status,
                AppUpdateStatus::Checking
                    | AppUpdateStatus::Downloading { .. }
                    | AppUpdateStatus::Installing
            );
        if busy {
            return;
        }
        let prev_ready = match &self.app.read(cx).app_update_status {
            AppUpdateStatus::Ready(pending) => Some(pending.clone()),
            _ => None,
        };
        let engine = self.engine(cx);
        let check_token = self.auto_update_stop.child_token();
        self.app.update(cx, |app, cx| {
            app.app_update_status = AppUpdateStatus::Checking;
            cx.notify();
        });
        let rx =
            bridge::spawn_tokio(async move { engine.check_for_update(true, check_token).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.app_update_status = match prev_ready {
                            Some(pending) => AppUpdateStatus::Ready(pending),
                            None => AppUpdateStatus::Failed {
                                message: "Update check task terminated unexpectedly.".to_string(),
                                retryable_info: None,
                            },
                        };
                        cx.notify();
                    });
                });
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(status) => {
                    this.apply_app_update_status(status, cx);
                }
                Err(AppError::Cancelled) => {
                    this.app.update(cx, |app, cx| {
                        if matches!(app.app_update_status, AppUpdateStatus::Checking) {
                            app.app_update_status = prev_ready
                                .map(AppUpdateStatus::Ready)
                                .unwrap_or(AppUpdateStatus::Idle);
                            cx.notify();
                        }
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    this.app.update(cx, |app, cx| {
                        if let Some(pending) = prev_ready {
                            app.app_update_status = AppUpdateStatus::Ready(pending);
                        } else if matches!(app.app_update_status, AppUpdateStatus::Checking) {
                            app.app_update_status = AppUpdateStatus::Failed {
                                message: msg.clone(),
                                retryable_info: None,
                            };
                        }
                        cx.notify();
                    });
                    this.push_toast(Toast::error(msg).title("Update check failed"), cx);
                }
            });
        })
        .detach();
    }

    pub fn download_app_update(&mut self, cx: &mut Context<Self>) {
        let info = {
            let status = &self.app.read(cx).app_update_status;
            match status {
                AppUpdateStatus::Available(info)
                    if info.has_update
                        && !info.exe_url.is_empty()
                        && !info.sha256_url.is_empty() =>
                {
                    Some(info.clone())
                }
                AppUpdateStatus::Failed {
                    retryable_info: Some(info),
                    ..
                } if info.has_update && !info.exe_url.is_empty() && !info.sha256_url.is_empty() => {
                    Some(info.clone())
                }
                _ => None,
            }
        };
        let Some(info) = info else {
            return;
        };
        self.start_download_app_update(info, true, cx);
    }

    fn start_download_app_update(
        &mut self,
        info: UpdateInfo,
        toast_on_error: bool,
        cx: &mut Context<Self>,
    ) {
        if self.app_update_cancel.is_some()
            || matches!(
                self.app.read(cx).app_update_status,
                AppUpdateStatus::Downloading { .. } | AppUpdateStatus::Installing
            )
            || info.exe_url.is_empty()
            || info.sha256_url.is_empty()
        {
            return;
        }

        let engine = self.engine(cx);
        let token = CancellationToken::new();
        self.app_update_cancel = Some(token.clone());
        self.app.update(cx, |app, cx| {
            app.app_update_status = AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 0,
                total: None,
            };
            cx.notify();
        });

        let retry_info = info.clone();
        let rx = bridge::spawn_tokio(async move { engine.download_update(info, token).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.app_update_cancel = None;
                    this.app.update(cx, |app, cx| {
                        app.app_update_status = AppUpdateStatus::Failed {
                            message: "Update download task terminated unexpectedly.".to_string(),
                            retryable_info: Some(retry_info),
                        };
                        cx.notify();
                    });
                });
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.app_update_cancel = None;
                match res {
                    Ok(pending) => {
                        this.apply_app_update_status(AppUpdateStatus::Ready(pending), cx);
                    }
                    Err(AppError::Cancelled) => {
                        this.app.update(cx, |app, cx| {
                            app.app_update_status = AppUpdateStatus::Available(retry_info);
                            cx.notify();
                        });
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.app.update(cx, |app, cx| {
                            app.app_update_status = AppUpdateStatus::Failed {
                                message: msg.clone(),
                                retryable_info: Some(retry_info),
                            };
                            cx.notify();
                        });
                        if toast_on_error {
                            this.push_toast(Toast::error(msg).title("Update download failed"), cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    pub fn install_pending_update(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.app.read(cx).app_update_status,
            AppUpdateStatus::Ready(_)
        ) {
            return;
        }
        if self.ops.read(cx).active_summary().0 > 0 {
            self.push_toast(
                Toast::warning("Finish active mod operations before restarting.")
                    .title("Operations in progress"),
                cx,
            );
            return;
        }

        let engine = self.engine(cx);
        self.app.update(cx, |app, cx| {
            app.app_update_status = AppUpdateStatus::Installing;
            cx.notify();
        });

        let rx = bridge::spawn_tokio(async move { engine.install_pending_update().await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        app.app_update_status = AppUpdateStatus::Failed {
                            message: "Update install task terminated unexpectedly.".to_string(),
                            retryable_info: None,
                        };
                        cx.notify();
                    });
                });
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(()) => {
                    cx.quit();
                }
                Err(err) => {
                    let msg = err.to_string();
                    this.app.update(cx, |app, cx| {
                        if matches!(app.app_update_status, AppUpdateStatus::Installing) {
                            app.app_update_status = AppUpdateStatus::Failed {
                                message: msg.clone(),
                                retryable_info: None,
                            };
                            cx.notify();
                        }
                    });
                    this.push_toast(Toast::error(msg).title("Update failed"), cx);
                }
            });
        })
        .detach();
    }

    pub fn cancel_app_update(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.app_update_cancel.take() {
            token.cancel();
            cx.notify();
        }
    }

    pub fn set_theme_preference(
        &mut self,
        pref: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.update(cx, |app, cx| {
            app.theme_pref = pref;
            cx.notify();
        });
        self.sync_appearance(window, cx);

        let engine = self.engine(cx);
        let patch = ConfigPatch {
            theme: Some(pref.into()),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(cfg) => {
                    this.app.update(cx, |app, cx| {
                        app.config = cfg;
                        cx.notify();
                    });
                }
                Err(err) => {
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save theme"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn set_backdrop_mode(
        &mut self,
        mode: BackdropMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.update(cx, |app, cx| {
            app.requested_backdrop = mode;
            cx.notify();
        });
        self.sync_appearance(window, cx);

        let engine = self.engine(cx);
        let patch = ConfigPatch {
            backdrop_mode: Some(mode.into()),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(cfg) => {
                    this.app.update(cx, |app, cx| {
                        app.config = cfg;
                        cx.notify();
                    });
                }
                Err(err) => {
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save backdrop"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn save_catalog_url(&mut self, url: String, cx: &mut Context<Self>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            self.push_toast(
                Toast::warning("Catalog URL cannot be empty.").title("Invalid catalog URL"),
                cx,
            );
            return;
        }
        let engine = self.engine(cx);
        let handle = self.window_handle;
        let patch = ConfigPatch {
            catalog_url: Some(trimmed),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(cfg) => {
                    let saved_url = cfg.catalog_url.clone();
                    this.app.update(cx, |app, cx| {
                        app.config = cfg;
                        cx.notify();
                    });
                    let input = this.catalog_url_input.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        if input.read(cx).value().as_ref() != saved_url {
                            input.update(cx, |input, cx| {
                                input.set_value(saved_url, window, cx);
                            });
                        }
                    });
                    this.push_toast(
                        Toast::success("Catalog URL saved.").title("Settings updated"),
                        cx,
                    );
                    this.refresh_catalog(true, cx);
                }
                Err(err) => {
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save catalog URL"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn reload_game_state(&mut self, game_id: String, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move { engine.get_game_state(&gid).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(gs)) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.app.update(cx, |app, cx| {
                    app.game_states.insert(game_id, gs);
                    app.sync_focused_mod_for_active_game();
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn handle_app_error(
        &mut self,
        game_id: &str,
        mod_id: Option<&str>,
        err: AppError,
        intent: ErrorIntent,
        cx: &mut Context<Self>,
    ) {
        let message = err.to_string();
        match err {
            AppError::Cancelled => {}
            AppError::Dependents {
                mod_id: target_id,
                dependents,
            } => {
                let mod_name = self.app.read(cx).mod_display_name(game_id, &target_id);
                let dialog = match intent {
                    ErrorIntent::Uninstall {
                        remove_modified_configs,
                    } => PendingDialog::DependentUninstall {
                        game_id: game_id.to_string(),
                        mod_id: target_id,
                        mod_name,
                        dependents,
                        remove_modified_configs,
                        message,
                    },
                    _ => PendingDialog::DependentDisable {
                        game_id: game_id.to_string(),
                        mod_id: target_id,
                        mod_name,
                        dependents,
                        message,
                    },
                };
                self.app.update(cx, |app, cx| {
                    app.pending_dialog = Some(dialog);
                    cx.notify();
                });
            }
            AppError::MissingDeps {
                mod_id: target_id,
                missing_deps,
                disabled_deps,
                not_installed,
            } => {
                let mod_name = self.app.read(cx).mod_display_name(game_id, &target_id);
                self.app.update(cx, |app, cx| {
                    app.pending_dialog = Some(PendingDialog::MissingDepsEnable {
                        game_id: game_id.to_string(),
                        mod_id: target_id,
                        mod_name,
                        missing_deps,
                        disabled_deps,
                        not_installed_deps: not_installed,
                        message,
                    });
                    cx.notify();
                });
            }
            AppError::Conflict {
                mod_id: target_id,
                conflict_mod_id,
                path,
            } => {
                self.app.update(cx, |app, cx| {
                    app.pending_dialog = Some(PendingDialog::Conflict {
                        game_id: game_id.to_string(),
                        mod_id: target_id,
                        conflict_mod_id,
                        path,
                        message,
                    });
                    cx.notify();
                });
            }
            AppError::ModConflict {
                mod_id: target_id,
                conflict_ids,
            } => {
                let names = {
                    let app = self.app.read(cx);
                    conflict_ids
                        .iter()
                        .map(|id| app.mod_display_name(game_id, id))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let title = format!(
                    "{} conflicts with enabled mod(s)",
                    self.app.read(cx).mod_display_name(game_id, &target_id)
                );
                self.push_toast(
                    Toast::error(format!("Disable conflicting mod(s) first: {names}")).title(title),
                    cx,
                );
            }
            AppError::EnabledModsExist {
                game_id: err_game_id,
                deployed_root,
                target_root,
            } => {
                let target_path = match intent {
                    ErrorIntent::FolderSwitch { target_path } => target_path,
                    _ => (!target_root.as_os_str().is_empty()).then_some(target_root),
                };
                self.app.update(cx, |app, cx| {
                    // Dismiss Import Loadout first so FolderSwitch never stacks over it.
                    if app
                        .import_loadout_dialog
                        .as_ref()
                        .is_some_and(|d| !d.applying)
                    {
                        app.import_loadout_dialog = None;
                    }
                    app.pending_dialog = Some(PendingDialog::FolderSwitch {
                        game_id: err_game_id,
                        deployed_root: (!deployed_root.as_os_str().is_empty())
                            .then_some(deployed_root),
                        target_path,
                        message,
                    });
                    cx.notify();
                });
            }
            AppError::FileLocked { path, .. } => {
                self.app.update(cx, |app, cx| {
                    app.pending_dialog = Some(PendingDialog::FileLocked {
                        game_id: game_id.to_string(),
                        path,
                        message,
                    });
                    cx.notify();
                });
            }
            _ => {
                let title = match mod_id {
                    Some(id) => {
                        let name = self.app.read(cx).mod_display_name(game_id, id);
                        format!("Operation failed ({name})")
                    }
                    None => match intent {
                        ErrorIntent::Enable => "Failed to enable mod".to_string(),
                        ErrorIntent::Disable => "Failed to disable mod".to_string(),
                        ErrorIntent::Uninstall { .. } => "Failed to uninstall mod".to_string(),
                        ErrorIntent::FolderSwitch { .. } => "Folder change failed".to_string(),
                        ErrorIntent::General => "Operation failed".to_string(),
                    },
                };
                self.push_toast(Toast::error(message).title(title), cx);
            }
        }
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
    ) -> impl IntoElement {
        let p = theme::shell_palette(cx);
        let view = cx.entity();
        let (counts, filtered) = {
            let app = self.app.read(cx);
            let counts = app
                .active_game()
                .map(|g| app.counts_for_game(&g.id))
                .unwrap_or_default();
            (counts, !app.search_query.trim().is_empty())
        };
        let content_width = self.content_width(window);
        let header_el = game_header::render_game_header(
            view.clone(),
            &self.app,
            &self.ops,
            content_width,
            window,
            cx,
        );
        let toolbar_el = mod_toolbar::render_mod_toolbar(
            view.clone(),
            &self.app,
            &self.search_input,
            counts,
            window,
            cx,
        );
        let list_el = mod_list::render_mod_list(
            view.clone(),
            &self.app,
            &self.ops,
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
                    // 3px outer accent ring when search narrows the list.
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

    fn render_home_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        home::render_home(view, &self.app, &self.ops, window, cx)
    }

    fn render_settings_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        settings::render_settings(
            view,
            &self.app,
            &self.ops,
            &self.catalog_url_input,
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
            window,
            cx,
        );

        let content_body = match active_view {
            WorkspaceView::Home => self.render_home_workspace(window, cx).into_any_element(),
            WorkspaceView::Game => self.render_game_workspace(window, cx).into_any_element(),
            WorkspaceView::Settings => self
                .render_settings_workspace(window, cx)
                .into_any_element(),
        };

        let status_bar_el = status_bar::render_status_bar(cx.entity(), &self.app, window, cx);
        let toast_layer = toasts::render_toast_layer(&self.toasts, window, cx);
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
                this.app.update(cx, |app, cx| {
                    app.active_view = WorkspaceView::Game;
                    cx.notify();
                });
                this.search_input.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickSearch, window, cx| {
                this.dispatch_global_shortcut(GlobalShortcutInput::SlashSearch, window, cx);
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
            .on_action(cx.listener(|this, _: &ModListToggle, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Space, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ModListInspect, window, cx| {
                this.dispatch_mod_row_key(ModRowKeyInput::Enter, window, cx);
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                if this.close_context_menu(window, cx) {
                    return;
                }
                if let Some(id) = this.active_dialog_id.take() {
                    window.close_dialog_by_id(id, cx);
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
                    }
                    this.app.update(cx, |app, cx| {
                        app.import_loadout_dialog = None;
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
                        this.app.update(cx, |app, cx| {
                            app.active_view = WorkspaceView::Home;
                            cx.notify();
                        });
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
            .when_some(toast_layer, |d, el| d.child(el))
            .when_some(context_menu_layer, |d, el| d.child(el))
    }
}
