use gpui_kit::{Context, FocusHandle, Window};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge,
    state::{ModFilter, ModRoleFilter, ModStateFilter, WorkspaceView},
};

use super::{RainstallerWindow, fetch_game_snapshot};

impl RainstallerWindow {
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
                if filter != ModFilter::All && app.state_filter == ModStateFilter::NotInstalled {
                    app.state_filter = ModStateFilter::All;
                }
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

    pub fn set_role_filter(&mut self, role_filter: ModRoleFilter, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.role_filter != role_filter {
                app.role_filter = role_filter;
                app.sync_focused_mod_for_active_game();
                cx.notify();
            }
        });
    }

    pub fn set_state_filter(&mut self, state_filter: ModStateFilter, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.state_filter != state_filter {
                app.state_filter = state_filter;
                app.sync_focused_mod_for_active_game();
                cx.notify();
            }
        });
    }

    pub fn reset_mod_filters(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.reset_mod_filters() {
                app.sync_focused_mod_for_active_game();
                cx.notify();
            }
        });
    }

    pub fn reset_mod_filters_and_focus(
        &mut self,
        return_focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut restore = false;
        self.app.update(cx, |app, cx| {
            if crate::mod_toolbar::activate_filter_quick_reset(app, || {
                restore = true;
            }) {
                cx.notify();
            }
        });
        if restore {
            return_focus.focus(window, cx);
        }
    }

    pub fn clear_keyboard_nav(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if app.keyboard_nav_active {
                app.keyboard_nav_active = false;
                cx.notify();
            }
        });
    }

    pub(super) fn open_inspector_for_mod(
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
        if closed {
            self.inspector_overlay_active = false;
            let return_focus = self.inspector_return_focus.take();
            if !self.is_dialog_open(window, cx) && !self.is_text_input_focused(window, cx) {
                let target = return_focus
                    .filter(|h| h.is_rendered(window))
                    .unwrap_or_else(|| self.focus_handle.clone());
                target.focus(window, cx);
            }
        }
    }

    pub fn toggle_inspector_files(&mut self, cx: &mut Context<Self>) {
        self.inspector_files_open = !self.inspector_files_open;
        cx.notify();
    }

    pub fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.filter = ModFilter::All;
            app.reset_mod_filters();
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
                            app.set_game_state(gid, gs);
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
                    app.set_game_state(game_id, gs);
                    app.sync_focused_mod_for_active_game();
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
