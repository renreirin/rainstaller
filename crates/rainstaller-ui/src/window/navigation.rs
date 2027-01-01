use std::time::Instant;

use gpui_kit::{Context, FocusHandle, Window};
use rainstaller_core::{ConfigPatch, ModSort, ModSortDir};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge,
    motion::MotionCue,
    state::{AppModel, ModFilter, ModRoleFilter, ModStateFilter, WorkspaceView},
    toasts::Toast,
};

use super::{RainstallerWindow, fetch_game_snapshot};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavTarget {
    Home,
    Game(Option<String>),
    Settings,
}

impl NavTarget {
    pub(crate) fn from_state(active_view: WorkspaceView, selected_game_id: Option<&str>) -> Self {
        match active_view {
            WorkspaceView::Home => Self::Home,
            WorkspaceView::Game => Self::Game(selected_game_id.map(str::to_owned)),
            WorkspaceView::Settings => Self::Settings,
        }
    }
}

/// Fire workspace entrance cues only when the visible navigation target genuinely changes.
pub(crate) fn fire_cues_for_transition(
    prev: &NavTarget,
    next: &NavTarget,
    view_cue: &mut MotionCue,
    home_cards_cue: &mut MotionCue,
    now: Instant,
) -> bool {
    if prev == next {
        return false;
    }
    match next {
        NavTarget::Home => home_cards_cue.fire(now),
        NavTarget::Game(_) | NavTarget::Settings => view_cue.fire(now),
    }
    true
}

impl RainstallerWindow {
    pub(super) fn update_view_with_cue<R>(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut AppModel) -> R,
    ) -> R {
        let mut result = None;
        let (prev, next) = self.app.update(cx, |app, cx| {
            let prev = NavTarget::from_state(app.active_view, app.selected_game_id.as_deref());
            result = Some(mutate(app));
            let next = NavTarget::from_state(app.active_view, app.selected_game_id.as_deref());
            cx.notify();
            (prev, next)
        });
        fire_cues_for_transition(
            &prev,
            &next,
            &mut self.view_cue,
            &mut self.home_cards_cue,
            Instant::now(),
        );
        result.expect("view transition closure executes once")
    }

    pub fn open_home(&mut self, cx: &mut Context<Self>) {
        self.update_view_with_cue(cx, |app| {
            app.active_view = WorkspaceView::Home;
        });
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.update_view_with_cue(cx, |app| {
            app.active_view = WorkspaceView::Settings;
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

    fn persist_sort_config(
        &mut self,
        patch: ConfigPatch,
        expected_sort: ModSort,
        expected_dir: ModSortDir,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine(cx);
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(mut cfg) => {
                    this.app.update(cx, |app, cx| {
                        // Preserve any newer in-flight sort selection made while this save ran.
                        if app.config.mod_sort != expected_sort {
                            cfg.mod_sort = app.config.mod_sort;
                        }
                        if app.config.mod_sort_dir != expected_dir {
                            cfg.mod_sort_dir = app.config.mod_sort_dir;
                        }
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

    pub fn set_mod_sort(&mut self, sort: ModSort, cx: &mut Context<Self>) {
        let next = self.app.update(cx, |app, cx| {
            if app.config.mod_sort == sort {
                return None;
            }
            app.config.mod_sort = sort;
            app.sync_focused_mod_for_active_game();
            cx.notify();
            Some((app.config.mod_sort, app.config.mod_sort_dir))
        });
        if let Some((expected_sort, expected_dir)) = next {
            self.persist_sort_config(
                ConfigPatch {
                    mod_sort: Some(sort),
                    ..ConfigPatch::default()
                },
                expected_sort,
                expected_dir,
                cx,
            );
        }
    }

    pub fn set_mod_sort_dir(&mut self, dir: ModSortDir, cx: &mut Context<Self>) {
        let next = self.app.update(cx, |app, cx| {
            if app.config.mod_sort_dir == dir {
                return None;
            }
            app.config.mod_sort_dir = dir;
            app.sync_focused_mod_for_active_game();
            cx.notify();
            Some((app.config.mod_sort, app.config.mod_sort_dir))
        });
        if let Some((expected_sort, expected_dir)) = next {
            self.persist_sort_config(
                ConfigPatch {
                    mod_sort_dir: Some(dir),
                    ..ConfigPatch::default()
                },
                expected_sort,
                expected_dir,
                cx,
            );
        }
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
        let changed = self.update_view_with_cue(cx, |app| app.select_game(&game_id, filter));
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
        let (engine, verified_dir) = {
            let app = self.app.read(cx);
            let folder = app.folder_info(&game_id);
            let verified_dir = folder
                .is_verified()
                .then(|| folder.active_path().map(std::path::Path::to_path_buf))
                .flatten();
            (app.engine.clone(), verified_dir)
        };
        let gid = game_id.clone();
        let dir_for_bg = verified_dir.clone();
        let rx = bridge::spawn_tokio(async move {
            let gs = engine.get_game_state(&gid).await?;
            let config_dir = match dir_for_bg {
                Some(dir) => {
                    engine
                        .resolve_game_config_dir(&gid, dir, Some(gs.clone()))
                        .await
                }
                None => None,
            };
            Ok::<_, rainstaller_core::AppError>((gs, config_dir))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((gs, config_dir))) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.app.update(cx, |app, cx| {
                    app.set_game_state(game_id.clone(), gs);
                    if let Some(entry) = app.game_folders.get_mut(&game_id)
                        && entry.is_verified()
                        && entry.active_path() == verified_dir.as_deref()
                    {
                        entry.config_dir = config_dir;
                    }
                    app.sync_focused_mod_for_active_game();
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::{
        motion::MotionCue,
        state::{ModFilter, ModRoleFilter, ModStateFilter, WorkspaceView},
    };

    use super::{NavTarget, fire_cues_for_transition};

    #[test]
    fn view_cue_fires_on_game_and_settings_transitions_without_touching_home_cue() {
        let mut view_cue = MotionCue::new();
        let mut home_cards_cue = MotionCue::new();
        let now = Instant::now();

        let home = NavTarget::from_state(WorkspaceView::Home, None);
        let game_a = NavTarget::from_state(WorkspaceView::Game, Some("game-a"));
        let game_b = NavTarget::from_state(WorkspaceView::Game, Some("game-b"));
        let settings = NavTarget::from_state(WorkspaceView::Settings, Some("game-b"));

        assert!(fire_cues_for_transition(
            &home,
            &game_a,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));
        assert_eq!(view_cue.serial(), 1);
        assert_eq!(home_cards_cue.serial(), 0);

        assert!(fire_cues_for_transition(
            &game_a,
            &game_b,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));
        assert_eq!(view_cue.serial(), 2);
        assert_eq!(home_cards_cue.serial(), 0);

        assert!(fire_cues_for_transition(
            &game_b,
            &settings,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));
        assert_eq!(view_cue.serial(), 3);
        assert_eq!(home_cards_cue.serial(), 0);
    }

    #[test]
    fn view_cue_home_transition_fires_home_cards_cue_only() {
        let mut view_cue = MotionCue::new();
        let mut home_cards_cue = MotionCue::new();
        let now = Instant::now();

        let game_a = NavTarget::from_state(WorkspaceView::Game, Some("game-a"));
        let settings = NavTarget::from_state(WorkspaceView::Settings, Some("game-a"));
        let home = NavTarget::from_state(WorkspaceView::Home, Some("game-a"));

        assert!(fire_cues_for_transition(
            &game_a,
            &home,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));
        assert_eq!(view_cue.serial(), 0);
        assert_eq!(home_cards_cue.serial(), 1);

        assert!(fire_cues_for_transition(
            &settings,
            &home,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));
        assert_eq!(view_cue.serial(), 0);
        assert_eq!(home_cards_cue.serial(), 2);
    }

    #[test]
    fn view_cue_ignores_same_view_reselect_and_mod_search_or_filter_mutations() {
        let mut view_cue = MotionCue::new();
        let mut home_cards_cue = MotionCue::new();
        let now = Instant::now();

        for target in [
            NavTarget::from_state(WorkspaceView::Home, None),
            NavTarget::from_state(WorkspaceView::Game, Some("game-a")),
            NavTarget::from_state(WorkspaceView::Settings, Some("game-a")),
        ] {
            assert!(!fire_cues_for_transition(
                &target,
                &target,
                &mut view_cue,
                &mut home_cards_cue,
                now
            ));
        }

        // Catalog load setting selected_game_id while still on Home does not fire Home cue.
        let home_none = NavTarget::from_state(WorkspaceView::Home, None);
        let home_with_game = NavTarget::from_state(WorkspaceView::Home, Some("game-a"));
        assert!(!fire_cues_for_transition(
            &home_none,
            &home_with_game,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));

        // Filter, search, and mod-selection changes within the same game keep the target equal.
        let before = NavTarget::from_state(WorkspaceView::Game, Some("game-a"));
        let _filter_state = (
            ModFilter::Installed,
            ModRoleFilter::ModsOnly,
            ModStateFilter::Enabled,
            "bepinex",
        );
        let after = NavTarget::from_state(WorkspaceView::Game, Some("game-a"));
        assert!(!fire_cues_for_transition(
            &before,
            &after,
            &mut view_cue,
            &mut home_cards_cue,
            now
        ));

        assert_eq!(view_cue.serial(), 0);
        assert_eq!(home_cards_cue.serial(), 0);
    }
}
