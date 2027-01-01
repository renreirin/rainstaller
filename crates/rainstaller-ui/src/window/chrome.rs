use std::time::Duration;

use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, DismissEvent, DispatchPhase, Focusable as _,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollStrategy,
    Styled as _, Window,
    base::{
        GlobalState,
        motion::{Transition, transition},
    },
    canvas,
    component::WindowExt as _,
};
use rainstaller_core::{ConfigPatch, WindowBounds as CoreWindowBounds};

use crate::{
    bridge, diagnostics, inspector, menus, mod_list, motion, platform_win, sidebar,
    state::{
        self, FocusPane, GlobalShortcutAction, GlobalShortcutInput, ModListNavKey, ModRowKeyAction,
        ModRowKeyInput, WorkspaceView,
    },
    theme::{self, BackdropMode, ThemePreference},
    toasts::Toast,
};

use super::{RainstallerWindow, apply_appearance_to_window};

const MIN_SIDEBAR_CONTENT_WIDTH: f32 = 256.0;
const SIDEBAR_SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

pub(super) struct SidebarSaveSlot<T> {
    pending: Option<T>,
}

impl<T> Default for SidebarSaveSlot<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}

impl<T> SidebarSaveSlot<T> {
    fn schedule(
        &mut self,
        nav: sidebar::SideNav,
        prev_collapsed: bool,
        prev_width: Option<f32>,
        spawn: impl FnOnce(Duration) -> T,
    ) -> bool {
        if sidebar_prefs_patch(nav, prev_collapsed, prev_width).is_some() {
            self.pending = Some(spawn(SIDEBAR_SAVE_DEBOUNCE));
            true
        } else {
            self.pending = None;
            false
        }
    }

    fn take_flush_patch(
        &mut self,
        nav: sidebar::SideNav,
        prev_collapsed: bool,
        prev_width: Option<f32>,
    ) -> Option<ConfigPatch> {
        self.pending = None;
        sidebar_prefs_patch(nav, prev_collapsed, prev_width)
    }

    #[cfg(test)]
    fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
}

fn sidebar_prefs_patch(
    nav: sidebar::SideNav,
    prev_collapsed: bool,
    prev_width: Option<f32>,
) -> Option<ConfigPatch> {
    let collapsed = !nav.expanded();
    let expanded_width = nav.last_expanded();
    let collapsed_changed = collapsed != prev_collapsed;
    let width_changed = nav.expanded()
        && (prev_width.unwrap_or(sidebar::SIDEBAR_DEFAULT) - expanded_width).abs() > 0.5;
    if !collapsed_changed && !width_changed {
        return None;
    }
    Some(ConfigPatch {
        sidebar_collapsed: collapsed_changed.then_some(collapsed),
        sidebar_width: width_changed.then_some(expanded_width),
        ..ConfigPatch::default()
    })
}

fn apply_sidebar_splitter_key(side_nav: &mut sidebar::SideNav, key: &str) -> bool {
    match key {
        "left" => side_nav.step(false),
        "right" => side_nav.step(true),
        "home" => *side_nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_MIN),
        "end" => *side_nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_MAX),
        _ => return false,
    }
    true
}

fn cancel_sidebar_drag_on_deactivation(
    active: bool,
    drag: &mut Option<(Point<Pixels>, f32)>,
    side_nav: &mut sidebar::SideNav,
) -> bool {
    if active {
        return false;
    }
    if drag.take().is_some() {
        side_nav.finish_drag();
        true
    } else {
        false
    }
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
        normal_rect: None,
    }
}

pub(super) fn should_record_bounds(restore_pending: bool) -> bool {
    !restore_pending
}

impl RainstallerWindow {
    pub fn push_toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        self.toast_overlay.update(cx, |overlay, cx| {
            overlay.push(toast, cx);
        });
    }

    pub(crate) fn copy_diagnostics(&mut self, window: &Window, cx: &mut Context<Self>) {
        let viewport = window.viewport_size();
        let viewport_width = f32::from(viewport.width).round().max(0.0) as u32;
        let viewport_height = f32::from(viewport.height).round().max(0.0) as u32;
        let scale_percent = (window.scale_factor() * 100.0).round().max(0.0) as u32;
        let display_count = cx.displays().len();
        let os = platform_win::format_os_version(platform_win::current_os_version());
        let last_error_log = diagnostics::last_error_log_status();
        let snapshot = diagnostics::build_diagnostic_snapshot(
            self.app.read(cx),
            self.last_os_appearance.system_is_dark,
            viewport_width,
            viewport_height,
            scale_percent,
            display_count,
            os,
            last_error_log,
        );
        let formatted = diagnostics::format_diagnostics(&snapshot);
        cx.write_to_clipboard(ClipboardItem::new_string(formatted));
        self.push_toast(Toast::success("Diagnostics copied to clipboard"), cx);
    }

    pub(super) fn record_window_bounds(&mut self, window: &Window) -> bool {
        if !should_record_bounds(self.bounds_restore_pending) {
            return false;
        }
        let placement_snap = platform_win::read_window_placement(window);
        let is_minimized = placement_snap
            .map(|p| p.minimized)
            .unwrap_or_else(|| platform_win::is_window_minimized(window));
        let placement = placement_snap.map(|p| (p.normal_rect, p.maximized));
        let current = capture_window_bounds(window);
        let next = state::next_persisted_window_bounds(
            self.last_valid_bounds,
            current,
            is_minimized,
            placement,
        );
        if next != self.last_valid_bounds {
            self.last_valid_bounds = next;
            self.bounds_dirty = true;
            true
        } else {
            false
        }
    }

    pub(super) fn on_window_bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn flush_window_bounds(&mut self, cx: &mut Context<Self>, blocking: bool) {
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

    pub(super) fn is_dialog_open(&self, window: &mut Window, cx: &mut App) -> bool {
        self.active_dialog_id.is_some()
            || self.update_dialog_id.is_some()
            || self.import_loadout_dialog_id.is_some()
            || self.launch_options_dialog_id.is_some()
            || self.app.read(cx).is_dialog_open()
            || window.has_active_dialog(cx)
    }

    pub(super) fn is_text_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_input.focus_handle(cx).is_focused(window)
            || self.catalog_url_input.focus_handle(cx).is_focused(window)
            || self.loadout_code_input.focus_handle(cx).is_focused(window)
            || self.launch_args_input.focus_handle(cx).is_focused(window)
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

    pub fn open_keyboard_context_menu(
        &mut self,
        position: Point<Pixels>,
        items: Vec<menus::FlyoutItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dialog_open(window, cx) || self.active_context_menu.is_some() {
            return;
        }
        self.open_context_menu(position, items, window, cx);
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

    pub(super) fn dispatch_global_shortcut(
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
            Some(GlobalShortcutAction::PasteLoadout) => {
                self.try_paste_loadout_from_clipboard(window, cx);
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

    pub(super) fn dispatch_mod_row_key(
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
                            .iter()
                            .find(|item| item.id == mod_id)
                            .cloned()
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

    fn mod_list_page_stride(&self) -> usize {
        let state = self.list_scroll.0.borrow();
        let viewport_h = f32::from(state.base_handle.bounds().size.height);
        let item_h = state
            .last_item_size
            .map(|s| f32::from(s.item.height))
            .unwrap_or_else(|| f32::from(mod_list::MOD_ROW_HEIGHT));
        state::compute_mod_list_page_stride(viewport_h, item_h)
    }

    pub(super) fn dispatch_mod_list_nav_key(
        &mut self,
        key: ModListNavKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog_open = self.is_dialog_open(window, cx) || self.active_context_menu.is_some();
        let root_focused = self.focus_handle.is_focused(window);
        let text_input_focused = self.is_text_input_focused(window, cx);
        let page_stride = self.mod_list_page_stride();
        let action = {
            let app = self.app.read(cx);
            let overlay_blocking = state::mod_row_keys_blocked(
                dialog_open,
                app.inspector_open && app.has_selected_mod(),
                self.is_inspector_overlay(window),
            );
            let visible_ids = app.visible_mod_ids_for_active_game();
            state::resolve_mod_list_nav_key(
                key,
                app.active_view,
                root_focused,
                text_input_focused,
                overlay_blocking,
                &visible_ids,
                app.focused_mod_id.as_deref(),
                page_stride,
            )
        };
        match action {
            Some(ModRowKeyAction::MoveFocus { mod_id, index }) => {
                self.app.update(cx, |app, cx| {
                    app.focused_mod_id = Some(mod_id);
                    app.keyboard_nav_active = true;
                    cx.notify();
                });
                let strategy = match key {
                    ModListNavKey::Home => ScrollStrategy::Top,
                    ModListNavKey::End => ScrollStrategy::Bottom,
                    ModListNavKey::PageUp | ModListNavKey::PageDown => ScrollStrategy::Nearest,
                };
                self.list_scroll.scroll_to_item(index, strategy);
            }
            _ => {
                cx.propagate();
            }
        }
    }

    fn current_focus_pane(
        &self,
        active_view: WorkspaceView,
        inspector_docked_open: bool,
        window: &Window,
        cx: &App,
    ) -> Option<FocusPane> {
        if self.sidebar_pane_focus.contains_focused(window, cx) {
            return Some(FocusPane::Sidebar);
        }
        match active_view {
            WorkspaceView::Game => {
                if self.search_input.focus_handle(cx).is_focused(window) {
                    Some(FocusPane::Search)
                } else if inspector_docked_open
                    && self.inspector_overlay_focus.contains_focused(window, cx)
                {
                    Some(FocusPane::Inspector)
                } else if self.focus_handle.is_focused(window) {
                    Some(FocusPane::ModList)
                } else {
                    None
                }
            }
            WorkspaceView::Home => (self.home_pane_focus.contains_focused(window, cx)
                || (self.focus_handle.is_focused(window) && self.app.read(cx).games().is_empty()))
            .then_some(FocusPane::Home),
            WorkspaceView::Settings => self
                .settings_pane_focus
                .contains_focused(window, cx)
                .then_some(FocusPane::Settings),
        }
    }

    pub(super) fn dispatch_focus_pane_cycle(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dialog_open(window, cx) || self.active_context_menu.is_some() {
            return;
        }
        let (active_view, inspector_open) = {
            let app = self.app.read(cx);
            (
                app.active_view,
                app.active_view == WorkspaceView::Game
                    && app.inspector_open
                    && app.has_selected_mod(),
            )
        };
        let inspector_overlay = self.is_inspector_overlay(window);
        if inspector_open && inspector_overlay {
            return;
        }
        let inspector_docked_open = inspector_open && !inspector_overlay;
        let current = self.current_focus_pane(active_view, inspector_docked_open, window, cx);
        let next =
            state::resolve_next_focus_pane(active_view, inspector_docked_open, current, forward);

        if next != FocusPane::ModList {
            self.clear_keyboard_nav(cx);
        }

        match next {
            FocusPane::Sidebar => {
                self.sidebar_toggle_focus.focus(window, cx);
            }
            FocusPane::Search => {
                self.search_input.focus_handle(cx).focus(window, cx);
            }
            FocusPane::ModList => {
                let target_index = self.app.update(cx, |app, cx| {
                    let visible = app.visible_mod_ids_for_active_game();
                    let next_id = state::sync_focused_mod(&visible, app.focused_mod_id.as_deref())
                        .or_else(|| visible.first().cloned());
                    let index = next_id
                        .as_deref()
                        .and_then(|id| visible.iter().position(|v| v == id));
                    app.focused_mod_id = next_id;
                    app.keyboard_nav_active = index.is_some();
                    cx.notify();
                    index
                });
                self.focus_handle.focus(window, cx);
                if let Some(ix) = target_index {
                    self.list_scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
                }
            }
            FocusPane::Inspector => {
                self.inspector_close_focus.focus(window, cx);
            }
            FocusPane::Home => {
                let first_card = self
                    .app
                    .read(cx)
                    .games()
                    .first()
                    .and_then(|g| self.home_card_focus.get(&g.id))
                    .cloned();
                if let Some(handle) = first_card {
                    handle.focus(window, cx);
                } else {
                    self.focus_handle.focus(window, cx);
                }
            }
            FocusPane::Settings => {
                self.catalog_url_input.focus_handle(cx).focus(window, cx);
            }
        }
    }

    pub(super) fn dispatch_open_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dialog_open(window, cx) || self.active_context_menu.is_some() {
            return;
        }
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        let target = {
            let app = self.app.read(cx);
            if app.active_view != WorkspaceView::Game
                || (app.inspector_open
                    && app.has_selected_mod()
                    && self.is_inspector_overlay(window))
            {
                None
            } else {
                app.active_game().and_then(|game| {
                    let focused_id = app.focused_mod_id.as_deref()?;
                    let rows = app.filtered_mods(&game.id);
                    let ix = rows.iter().position(|item| item.id == focused_id)?;
                    Some((game.id.clone(), focused_id.to_string(), ix))
                })
            }
        };
        let Some((gid, mod_id, ix)) = target else {
            cx.propagate();
            return;
        };
        self.list_scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        let (list_bounds, scroll_y, row_height) = {
            let state = self.list_scroll.0.borrow();
            let list_bounds = state.base_handle.bounds();
            let scroll_y = state.base_handle.offset().y;
            let row_height = state
                .last_item_size
                .map(|s| s.item.height)
                .unwrap_or(mod_list::MOD_ROW_HEIGHT);
            (list_bounds, scroll_y, row_height)
        };
        let anchor = mod_list::resolve_mod_row_menu_anchor(list_bounds, scroll_y, row_height, ix);
        let items = mod_list::build_mod_context_menu(cx.entity(), gid, mod_id, cx);
        self.open_context_menu(anchor, items, window, cx);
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
        let (effective, snapshot) =
            apply_appearance_to_window(window, pref, req_backdrop, anim, cx);
        self.last_os_appearance = snapshot;
        self.app.update(cx, |app, cx| {
            app.effective_backdrop = effective;
            app.system_prefers_reduced_motion = snapshot.prefers_reduced_motion;
            cx.notify();
        });
        self.toast_overlay.update(cx, |overlay, cx| {
            overlay.notify_appearance_changed(cx);
        });
    }

    pub(super) fn sync_os_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (pref, req_backdrop, current_effective, anim) = {
            let app = self.app.read(cx);
            (
                app.theme_pref,
                app.requested_backdrop,
                app.effective_backdrop,
                app.animations_enabled,
            )
        };
        let next = platform_win::read_os_appearance_snapshot();
        let plan = platform_win::plan_os_appearance_sync(self.last_os_appearance, next, pref);
        self.last_os_appearance = next;
        if !plan.any_changed() {
            return;
        }

        if plan.backdrop_changed || plan.theme_changed {
            let effective = if plan.backdrop_changed {
                let eff = platform_win::window_hwnd(window)
                    .map(|hwnd| {
                        platform_win::apply_windows_backdrop(
                            hwnd,
                            req_backdrop,
                            plan.resolved_is_dark,
                        )
                    })
                    .unwrap_or(BackdropMode::Solid);
                window.set_background_appearance(eff.window_background());
                eff
            } else {
                current_effective
            };
            theme::apply_fluent_theme_with_reduced(
                plan.resolved_is_dark,
                next.accent_argb,
                effective,
                anim,
                next.prefers_reduced_motion,
                cx,
            );
            self.app.update(cx, |app, cx| {
                app.effective_backdrop = effective;
                app.system_prefers_reduced_motion = next.prefers_reduced_motion;
                cx.notify();
            });
            self.toast_overlay.update(cx, |overlay, cx| {
                overlay.notify_appearance_changed(cx);
            });
            cx.notify();
        } else if plan.motion_changed {
            motion::apply_motion_policy_with(anim, next.prefers_reduced_motion, cx);
            self.app.update(cx, |app, cx| {
                app.system_prefers_reduced_motion = next.prefers_reduced_motion;
                cx.notify();
            });
            self.toast_overlay.update(cx, |overlay, cx| {
                overlay.notify_appearance_changed(cx);
            });
            cx.notify();
        }
    }

    pub fn set_animations_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let os_reduced = motion::apply_motion_policy(enabled, cx);
        self.last_os_appearance.prefers_reduced_motion = os_reduced;
        self.app.update(cx, |app, cx| {
            app.animations_enabled = enabled;
            app.system_prefers_reduced_motion = os_reduced;
            cx.notify();
        });
        self.toast_overlay.update(cx, |overlay, cx| {
            overlay.notify_appearance_changed(cx);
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

    pub(super) fn visible_sidebar_width(&self, window: &Window) -> f32 {
        self.side_width.min(Self::sidebar_limit(window))
    }

    pub(super) fn content_width(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width) - self.visible_sidebar_width(window)).max(0.0)
    }

    pub(super) fn is_inspector_overlay(&self, window: &Window) -> bool {
        self.inspector_overlay.unwrap_or_else(|| {
            inspector::resolve_inspector_overlay_mode(None, self.content_width(window))
        })
    }

    pub(super) fn resizing_sidebar(&self) -> bool {
        self.sidebar_drag.is_some()
    }

    pub(super) fn sample_side_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.side_nav.width();
        let policy = if self.resizing_sidebar() || cx.reduce_motion() {
            Transition::new(Duration::ZERO)
        } else {
            motion::fluent(motion::MOTION_MED_MS, motion::ease_move)
        };
        self.side_width = transition(("sidebar-width", "w"), target, policy, window, cx);
    }

    pub(super) fn on_window_activation_changed(
        &mut self,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !active {
            self.close_context_menu(window, cx);
            if cancel_sidebar_drag_on_deactivation(
                active,
                &mut self.sidebar_drag,
                &mut self.side_nav,
            ) {
                self.flush_sidebar_prefs(cx, false);
                cx.notify();
            }
        }
    }

    pub(super) fn finish_sidebar_drag_for_close(&mut self) {
        cancel_sidebar_drag_on_deactivation(false, &mut self.sidebar_drag, &mut self.side_nav);
    }

    fn schedule_sidebar_prefs_save(&mut self, cx: &mut Context<Self>) {
        let (prev_collapsed, prev_width) = {
            let cfg = &self.app.read(cx).config;
            (cfg.sidebar_collapsed, cfg.sidebar_width)
        };
        self.sidebar_save
            .schedule(self.side_nav, prev_collapsed, prev_width, |delay| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update(cx, |this, cx| {
                        this.flush_sidebar_prefs(cx, false);
                    });
                })
            });
    }

    pub(super) fn flush_sidebar_prefs(&mut self, cx: &mut Context<Self>, blocking: bool) {
        let (prev_collapsed, prev_width) = {
            let cfg = &self.app.read(cx).config;
            (cfg.sidebar_collapsed, cfg.sidebar_width)
        };
        let Some(patch) =
            self.sidebar_save
                .take_flush_patch(self.side_nav, prev_collapsed, prev_width)
        else {
            return;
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
        if blocking {
            let _ = bridge::runtime().block_on(engine.update_settings(patch));
            return;
        }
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
        self.flush_sidebar_prefs(cx, false);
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
        self.flush_sidebar_prefs(cx, false);
        cx.notify();
    }

    pub fn handle_sidebar_splitter_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !apply_sidebar_splitter_key(&mut self.side_nav, key) {
            return false;
        }
        self.sidebar_drag = None;
        self.schedule_sidebar_prefs_save(cx);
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

    pub(super) fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) {
        if cancel_sidebar_drag_on_deactivation(false, &mut self.sidebar_drag, &mut self.side_nav) {
            self.flush_sidebar_prefs(cx, false);
            cx.notify();
        }
    }

    pub(super) fn render_sidebar_drag_capture(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct FakeTaskHandle {
        cancelled: Arc<AtomicBool>,
    }

    impl Drop for FakeTaskHandle {
        fn drop(&mut self) {
            self.cancelled.store(true, Ordering::SeqCst);
        }
    }

    struct FakeClock {
        now_ms: u64,
        scheduled: Vec<(u64, Arc<AtomicBool>, ConfigPatch)>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now_ms: 0,
                scheduled: Vec::new(),
            }
        }

        fn spawn(&mut self, delay: Duration, patch: ConfigPatch) -> FakeTaskHandle {
            let cancelled = Arc::new(AtomicBool::new(false));
            let deadline = self.now_ms + delay.as_millis() as u64;
            self.scheduled
                .push((deadline, Arc::clone(&cancelled), patch));
            FakeTaskHandle { cancelled }
        }

        fn advance(&mut self, delta_ms: u64) -> Vec<ConfigPatch> {
            self.now_ms += delta_ms;
            let mut fired = Vec::new();
            let mut remaining = Vec::new();
            for (deadline, cancelled, patch) in self.scheduled.drain(..) {
                if cancelled.load(Ordering::SeqCst) {
                    continue;
                }
                if deadline <= self.now_ms {
                    fired.push(patch);
                } else {
                    remaining.push((deadline, cancelled, patch));
                }
            }
            self.scheduled = remaining;
            fired
        }
    }

    #[test]
    fn window_deactivation_cancels_active_sidebar_drag_and_noops_when_idle() {
        let mut nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_DEFAULT);
        nav.drag_to(220.4);
        let mut drag = Some((point(px(184.0), px(20.0)), sidebar::SIDEBAR_DEFAULT));

        assert!(!cancel_sidebar_drag_on_deactivation(
            true, &mut drag, &mut nav
        ));
        assert!(drag.is_some());
        assert_eq!(nav.width(), 220.4);

        assert!(cancel_sidebar_drag_on_deactivation(
            false, &mut drag, &mut nav
        ));
        assert!(drag.is_none());
        assert_eq!(nav.width(), 220.0);
        assert_eq!(nav.last_expanded(), 220.0);

        // No-op safely when no drag is active.
        assert!(!cancel_sidebar_drag_on_deactivation(
            false, &mut drag, &mut nav
        ));
        assert!(drag.is_none());
        assert_eq!(nav.width(), 220.0);
    }

    #[test]
    fn keyboard_sidebar_resize_debounces_400ms_and_persists_once() {
        let mut nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_DEFAULT);
        let mut saved_collapsed = false;
        let mut saved_width = Some(sidebar::SIDEBAR_DEFAULT);
        let mut slot: SidebarSaveSlot<FakeTaskHandle> = SidebarSaveSlot::default();
        let mut clock = FakeClock::new();

        for step in 0..3 {
            assert!(apply_sidebar_splitter_key(&mut nav, "right"));
            let patch =
                sidebar_prefs_patch(nav, saved_collapsed, saved_width).expect("step changes width");
            assert!(slot.schedule(nav, saved_collapsed, saved_width, |delay| {
                assert_eq!(delay, SIDEBAR_SAVE_DEBOUNCE);
                clock.spawn(delay, patch)
            }));
            if step < 2 {
                assert!(clock.advance(150).is_empty());
            }
        }

        assert!(clock.advance(399).is_empty());
        let fired = clock.advance(1);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].sidebar_width, Some(nav.last_expanded()));
        saved_collapsed = fired[0].sidebar_collapsed.unwrap_or(saved_collapsed);
        saved_width = fired[0].sidebar_width.or(saved_width);
        assert!(sidebar_prefs_patch(nav, saved_collapsed, saved_width).is_none());
    }

    #[test]
    fn keyboard_resize_returning_to_saved_width_cancels_pending_save() {
        let mut nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_DEFAULT);
        let saved_collapsed = false;
        let saved_width = Some(sidebar::SIDEBAR_DEFAULT);
        let mut slot: SidebarSaveSlot<FakeTaskHandle> = SidebarSaveSlot::default();
        let mut clock = FakeClock::new();

        assert!(apply_sidebar_splitter_key(&mut nav, "right"));
        let patch = sidebar_prefs_patch(nav, saved_collapsed, saved_width).unwrap();
        assert!(slot.schedule(nav, saved_collapsed, saved_width, |delay| {
            clock.spawn(delay, patch)
        }));
        assert!(slot.has_pending());

        assert!(clock.advance(100).is_empty());
        assert!(apply_sidebar_splitter_key(&mut nav, "left"));
        assert!(!slot.schedule(nav, saved_collapsed, saved_width, |_| {
            unreachable!("reverted width should not schedule a save")
        }));
        assert!(!slot.has_pending());
        assert!(clock.advance(500).is_empty());
    }

    #[test]
    fn immediate_save_and_close_flush_cancel_pending_debounce() {
        let mut nav = sidebar::SideNav::new(true, sidebar::SIDEBAR_DEFAULT);
        let saved_collapsed = false;
        let saved_width = Some(sidebar::SIDEBAR_DEFAULT);
        let mut slot: SidebarSaveSlot<FakeTaskHandle> = SidebarSaveSlot::default();
        let mut clock = FakeClock::new();

        assert!(apply_sidebar_splitter_key(&mut nav, "right"));
        let pending_patch = sidebar_prefs_patch(nav, saved_collapsed, saved_width).unwrap();
        assert!(slot.schedule(nav, saved_collapsed, saved_width, |delay| {
            clock.spawn(delay, pending_patch)
        }));

        // Window closes or an immediate save runs 100ms later before the debounce fires.
        assert!(clock.advance(100).is_empty());
        let flushed = slot
            .take_flush_patch(nav, saved_collapsed, saved_width)
            .expect("flushes latest keyboard width");
        assert_eq!(flushed.sidebar_width, Some(sidebar::SIDEBAR_DEFAULT + 16.0));
        assert!(!slot.has_pending());

        // The cancelled debounce task must never fire later.
        assert!(clock.advance(500).is_empty());
    }

    #[test]
    fn bounds_restore_guard_ignores_events_until_settled() {
        assert!(!should_record_bounds(true));
        assert!(should_record_bounds(false));
    }

    #[test]
    fn startup_restore_fallback_maximizes_only_when_native_restore_fails() {
        assert_eq!(
            super::super::resolve_startup_restore_actions(true, true, false),
            (false, true)
        );
        assert_eq!(
            super::super::resolve_startup_restore_actions(true, false, false),
            (false, true)
        );
        assert_eq!(
            super::super::resolve_startup_restore_actions(false, true, false),
            (true, true)
        );
        assert_eq!(
            super::super::resolve_startup_restore_actions(false, true, true),
            (false, false)
        );
        assert_eq!(
            super::super::resolve_startup_restore_actions(false, false, false),
            (false, false)
        );
    }
}
