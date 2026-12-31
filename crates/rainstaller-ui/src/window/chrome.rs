use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, DispatchPhase, Focusable as _, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollStrategy, Styled as _, Window,
    base::{
        GlobalState,
        motion::{Transition, transition},
    },
    canvas,
    component::WindowExt as _,
};
use rainstaller_core::{ConfigPatch, WindowBounds as CoreWindowBounds};

use crate::{
    bridge, inspector, menus, mod_list, sidebar,
    state::{self, GlobalShortcutAction, GlobalShortcutInput, ModRowKeyAction, ModRowKeyInput},
    theme::{self, BackdropMode, ThemePreference},
    toasts::{self, Toast},
};

use super::{RainstallerWindow, apply_appearance_to_window};

const MIN_SIDEBAR_CONTENT_WIDTH: f32 = 256.0;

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

    pub(super) fn record_window_bounds(&mut self, window: &Window) -> bool {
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
            || self.app.read(cx).is_dialog_open()
            || window.has_active_dialog(cx)
    }

    pub(super) fn is_text_input_focused(&self, window: &Window, cx: &App) -> bool {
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
        let (effective, snapshot) =
            apply_appearance_to_window(window, pref, req_backdrop, anim, cx);
        self.last_os_appearance = snapshot;
        self.app.update(cx, |app, cx| {
            app.effective_backdrop = effective;
            app.system_prefers_reduced_motion = snapshot.prefers_reduced_motion;
            cx.notify();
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
        let next = theme::read_os_appearance_snapshot();
        let plan = theme::plan_os_appearance_sync(self.last_os_appearance, next, pref);
        self.last_os_appearance = next;
        if !plan.any_changed() {
            return;
        }

        if plan.backdrop_changed || plan.theme_changed {
            let effective = if plan.backdrop_changed {
                let eff = theme::window_hwnd(window)
                    .map(|hwnd| {
                        theme::apply_windows_backdrop(hwnd, req_backdrop, plan.resolved_is_dark)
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
            cx.notify();
        } else if plan.motion_changed {
            theme::apply_motion_policy_with(anim, next.prefers_reduced_motion, cx);
            self.app.update(cx, |app, cx| {
                app.system_prefers_reduced_motion = next.prefers_reduced_motion;
                cx.notify();
            });
            cx.notify();
        }
    }

    pub fn set_animations_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let os_reduced = theme::apply_motion_policy(enabled, cx);
        self.last_os_appearance.prefers_reduced_motion = os_reduced;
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
