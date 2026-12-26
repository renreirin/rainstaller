use std::path::PathBuf;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Task,
    UniformListScrollHandle, Window,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, TitleBar, WindowExt as _,
        button::{Button, ButtonVariants as _},
        dialog::DialogId,
        h_flex,
        input::{Input, InputEvent, InputState},
        notification::Notification,
        v_flex,
    },
    div, prelude::FluentBuilder as _,
};
use rainstaller_core::{
    AppError, CatalogSource, ConfigPatch, CoreEngine, CoreEvent, GameState,
};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge, game_header, mod_toolbar, sidebar,
    state::{
        APP_KEY_CONTEXT, AppModel, DismissOverlay, FocusSearch, GameFolderInfo, ModFilter,
        OpenSettings, OpsModel, PendingDialog, RefreshCatalog, ToggleSidebar, WorkspaceView,
    },
    theme::{self, BackdropMode, ThemePreference},
};

#[allow(dead_code)] // Disable/Uninstall/Enable variants constructed by Task 11 handlers.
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
    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs).
    pub list_scroll: UniformListScrollHandle,
    pub focus_handle: FocusHandle,
    #[allow(dead_code)] // Consumed in Task 11 (inspector.rs).
    pub inspector_files_open: bool,
    pub active_dialog_id: Option<DialogId>,
    window_handle: AnyWindowHandle,
    _subscriptions: Vec<Subscription>,
    _event_task: Task<()>,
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

fn push_toast(window_handle: AnyWindowHandle, note: Notification, cx: &mut App) {
    let _ = window_handle.update(cx, |_, window, cx| {
        window.push_notification(note, cx);
    });
}

fn apply_appearance_to_window(
    window: &mut Window,
    theme_pref: ThemePreference,
    requested_backdrop: BackdropMode,
    cx: &mut App,
) -> BackdropMode {
    let (system_is_dark, _) = theme::read_windows_appearance();
    let is_dark = theme_pref.resolve_dark(system_is_dark);
    let effective = theme::window_hwnd(window)
        .map(|hwnd| theme::apply_windows_backdrop(hwnd, requested_backdrop, is_dark))
        .unwrap_or(BackdropMode::Solid);
    window.set_background_appearance(effective.window_background());
    theme::apply_fluent_theme(theme_pref, effective, cx);
    effective
}

impl RainstallerWindow {
    pub fn new(engine: CoreEngine, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_pref = ThemePreference::System;
        let initial_backdrop = BackdropMode::Mica;
        let effective_backdrop =
            apply_appearance_to_window(window, initial_pref, initial_backdrop, cx);

        let app = cx.new(|_| {
            let mut model = AppModel::new(engine.clone());
            model.theme_pref = initial_pref;
            model.requested_backdrop = initial_backdrop;
            model.effective_backdrop = effective_backdrop;
            model
        });
        let ops = cx.new(|_| OpsModel::new());
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search mods…"));
        let catalog_url_input = cx.new(|cx| InputState::new(window, cx).placeholder("https://…"));
        let list_scroll = UniformListScrollHandle::new();
        let focus_handle = cx.focus_handle();
        let window_handle = window.window_handle();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&app, |_, _, cx| cx.notify()));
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
                            cx.notify();
                        }
                    });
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

        let view = Self {
            app,
            ops,
            search_input,
            catalog_url_input,
            list_scroll,
            focus_handle,
            inspector_files_open: false,
            active_dialog_id: None,
            window_handle,
            _subscriptions: subscriptions,
            _event_task: event_task,
        };

        // Run live startup sequence against CoreEngine on the shared Tokio runtime.
        let startup_engine = engine;
        let startup_rx = bridge::spawn_tokio(async move {
            let settings = startup_engine.get_settings().await;
            let fetch = startup_engine
                .fetch_catalog(false, CancellationToken::new())
                .await;
            let meta = startup_engine.get_catalog_meta().await.ok();
            let game_folders = settings
                .as_ref()
                .map(|c| c.game_folders.clone())
                .unwrap_or_default();

            let mut snapshots = Vec::new();
            if let Ok(ref fetch_res) = fetch
                && let Some(ref catalog) = fetch_res.catalog
            {
                for game in &catalog.games {
                    let override_path = game_folders
                        .get(&game.id)
                        .filter(|p| !p.as_os_str().is_empty())
                        .cloned();
                    let snap = fetch_game_snapshot(&startup_engine, &game.id, override_path).await;
                    snapshots.push((game.id.clone(), snap));
                }
            }

            (settings, fetch, meta, snapshots)
        });

        view.app.update(cx, |app, cx| {
            app.catalog_loading = true;
            cx.notify();
        });

        cx.spawn(async move |this, cx| {
            let Ok((settings, fetch, meta, snapshots)) = startup_rx.recv().await else {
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
                let mut sync_url: Option<String> = None;
                let mut sync_theme: Option<(ThemePreference, BackdropMode)> = None;
                let handle = this.window_handle;

                this.app.update(cx, |app, cx| {
                    app.catalog_loading = false;
                    app.catalog_meta = meta;

                    if let Ok(cfg) = settings {
                        let pref = ThemePreference::from(cfg.theme);
                        sync_url = Some(cfg.catalog_url.clone());
                        sync_theme = Some((pref, app.requested_backdrop));
                        app.theme_pref = pref;
                        app.config = cfg;
                    }

                    match fetch {
                        Ok(res) => {
                            app.catalog_source = res.source;
                            app.offline_error = res.offline_error;
                            app.catalog_error = None;
                            if let Some(catalog) = res.catalog {
                                if app.selected_game_id.is_none()
                                    || !catalog
                                        .games
                                        .iter()
                                        .any(|g| Some(g.id.as_str()) == app.selected_game_id.as_deref())
                                {
                                    app.selected_game_id =
                                        catalog.games.first().map(|g| g.id.clone());
                                }
                                app.catalog = Some(catalog);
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
                    cx.notify();
                });

                if sync_url.is_some() || sync_theme.is_some() {
                    let catalog_url_input = this.catalog_url_input.clone();
                    let app_entity = this.app.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        if let Some(url) = sync_url
                            && catalog_url_input.read(cx).value().as_ref() != url
                        {
                            catalog_url_input.update(cx, |input, cx| {
                                input.set_value(url, window, cx);
                            });
                        }
                        if let Some((pref, req_backdrop)) = sync_theme {
                            let effective =
                                apply_appearance_to_window(window, pref, req_backdrop, cx);
                            app_entity.update(cx, |app, cx| {
                                app.effective_backdrop = effective;
                                cx.notify();
                            });
                        }
                    });
                }
            });
        })
        .detach();

        view
    }

    pub fn sync_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (pref, req_backdrop) = {
            let app = self.app.read(cx);
            (app.theme_pref, app.requested_backdrop)
        };
        let effective = apply_appearance_to_window(window, pref, req_backdrop, cx);
        self.app.update(cx, |app, cx| {
            app.effective_backdrop = effective;
            cx.notify();
        });
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            app.sidebar_collapsed = !app.sidebar_collapsed;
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
            if app.filter != filter {
                app.filter = filter;
                cx.notify();
            }
        });
    }

    fn engine(&self, cx: &App) -> CoreEngine {
        self.app.read(cx).engine.clone()
    }

    pub fn refresh_catalog(&mut self, force: bool, cx: &mut Context<Self>) {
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
                                if app.selected_game_id.is_none()
                                    || !catalog
                                        .games
                                        .iter()
                                        .any(|g| Some(g.id.as_str()) == app.selected_game_id.as_deref())
                                {
                                    app.selected_game_id =
                                        catalog.games.first().map(|g| g.id.clone());
                                }
                                app.catalog = Some(catalog);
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
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn select_game(&mut self, game_id: String, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            let changed = app.selected_game_id.as_deref() != Some(game_id.as_str());
            app.active_view = WorkspaceView::Game;
            app.selected_game_id = Some(game_id.clone());
            if changed {
                app.selected_mod_id = None;
                app.inspector_open = false;
            }
            cx.notify();
        });
        self.reload_game_state(game_id, cx);
    }

    pub fn pick_game_folder(
        &mut self,
        game_id: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                Ok(()) => {
                    let cfg = engine.get_settings().await.ok();
                    let override_path = cfg
                        .as_ref()
                        .and_then(|c| c.game_folders.get(&gid))
                        .filter(|p| !p.as_os_str().is_empty())
                        .cloned();
                    let snap = fetch_game_snapshot(&engine, &gid, override_path).await;
                    Ok((cfg, snap))
                }
                Err(err) => Err(err),
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok((cfg, (folder, state, _err))) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(cfg) = cfg {
                            app.config = cfg;
                        }
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        cx.notify();
                    });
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
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move {
            engine.reset_game_folder(&gid).await?;
            let cfg = engine.get_settings().await.ok();
            let snap = fetch_game_snapshot(&engine, &gid, None).await;
            Ok::<_, AppError>((cfg, snap))
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok((cfg, (folder, state, _err))) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(cfg) = cfg {
                            app.config = cfg;
                        }
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        cx.notify();
                    });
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

    #[allow(dead_code)] // Consumed in Task 11 (dialogs.rs).
    pub fn confirm_folder_switch(
        &mut self,
        game_id: String,
        target_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine(cx);
        let gid = game_id.clone();
        let target_for_intent = target_path.clone();
        let rx = bridge::spawn_tokio(async move {
            let token = CancellationToken::new();
            let mut prev_count = usize::MAX;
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
                engine.disable_mod(&gid, &mod_id, true, token.clone()).await?;
            }

            if let Some(path) = target_path {
                engine.set_game_folder(&gid, path).await?;
            } else {
                engine.reset_game_folder(&gid).await?;
            }

            let cfg = engine.get_settings().await.ok();
            let override_path = cfg
                .as_ref()
                .and_then(|c| c.game_folders.get(&gid))
                .filter(|p| !p.as_os_str().is_empty())
                .cloned();
            let snap = fetch_game_snapshot(&engine, &gid, override_path).await;
            Ok::<_, AppError>((cfg, snap))
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok((cfg, (folder, state, _err))) => {
                    this.app.update(cx, |app, cx| {
                        app.pending_dialog = None;
                        if let Some(cfg) = cfg {
                            app.config = cfg;
                        }
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.game_states.insert(game_id.clone(), gs);
                        }
                        cx.notify();
                    });
                }
                Err(err) => {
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
            });
        })
        .detach();
    }

    pub fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let handle = self.window_handle;
        let rx = bridge::spawn_tokio(async move { engine.open_folder(path).await });
        cx.spawn(async move |_, cx| {
            let Ok(Err(err)) = rx.recv().await else {
                return;
            };
            cx.update(|cx| {
                push_toast(
                    handle,
                    Notification::error(err.to_string()).title("Failed to open folder"),
                    cx,
                );
            });
        })
        .detach();
    }

    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs / inspector.rs).
    pub fn install_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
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
                    push_toast(
                        this.window_handle,
                        Notification::error("Install task terminated unexpectedly.")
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
                        this.handle_app_error(&game_id, Some(&mod_id), err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs / inspector.rs / dialogs.rs).
    pub fn toggle_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        enable: bool,
        cascade: bool,
        cx: &mut Context<Self>,
    ) {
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
                engine.enable_mod(&gid, &mid, cascade, token).await
            } else {
                engine.disable_mod(&gid, &mid, cascade, token).await
            }
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    push_toast(
                        this.window_handle,
                        Notification::error("Toggle task terminated unexpectedly.")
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
                    Ok(_) => {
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

    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs / inspector.rs).
    pub fn update_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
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
                    push_toast(
                        this.window_handle,
                        Notification::error("Update task terminated unexpectedly.")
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
                        this.reload_game_state(game_id, cx);
                    }
                    Err(err) => {
                        this.handle_app_error(&game_id, Some(&mod_id), err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn update_all(&mut self, game_id: String, cx: &mut Context<Self>) {
        if self.app.read(cx).updating_all {
            return;
        }
        let engine = self.engine(cx);
        self.app.update(cx, |app, cx| {
            app.updating_all = true;
            cx.notify();
        });
        self.ops.update(cx, |ops, cx| {
            ops.begin_game_op(&game_id);
            cx.notify();
        });
        let gid = game_id.clone();
        let rx = bridge::spawn_tokio(async move {
            engine.update_all(&gid, CancellationToken::new()).await
        });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_game_op(&game_id);
                        cx.notify();
                    });
                    this.app.update(cx, |app, cx| {
                        app.updating_all = false;
                        cx.notify();
                    });
                    push_toast(
                        this.window_handle,
                        Notification::error("Update All task terminated unexpectedly.")
                            .title("Update All failed"),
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
                this.app.update(cx, |app, cx| {
                    app.updating_all = false;
                    cx.notify();
                });
                let handle = this.window_handle;
                match res {
                    Ok(summary) => {
                        if summary.failed.is_empty() {
                            let count = summary.updated.len();
                            if count > 0 {
                                push_toast(
                                    handle,
                                    Notification::success(format!("Updated {count} mod(s)."))
                                        .title("Updates complete"),
                                    cx,
                                );
                            }
                        } else {
                            let failed_list: Vec<String> = summary
                                .failed
                                .iter()
                                .map(|(id, err)| format!("{id}: {err}"))
                                .collect();
                            push_toast(
                                handle,
                                Notification::warning(failed_list.join("; "))
                                    .title(format!(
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
                        this.handle_app_error(&game_id, None, err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs / inspector.rs).
    pub fn request_uninstall_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        cx: &mut Context<Self>,
    ) {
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

    #[allow(dead_code)] // Consumed in Task 11 (dialogs.rs).
    pub fn confirm_uninstall_mod(
        &mut self,
        game_id: String,
        mod_id: String,
        cascade: bool,
        remove_modified_configs: bool,
        cx: &mut Context<Self>,
    ) {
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
                    push_toast(
                        this.window_handle,
                        Notification::error("Uninstall task terminated unexpectedly.")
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
                    Ok(_) => {
                        let key = AppModel::verify_result_key(&game_id, &mod_id);
                        this.app.update(cx, |app, cx| {
                            app.verify_results.remove(&key);
                            if app.selected_mod_id.as_deref() == Some(mod_id.as_str()) {
                                app.selected_mod_id = None;
                                app.inspector_open = false;
                            }
                            cx.notify();
                        });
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

    #[allow(dead_code)] // Consumed in Task 11 (inspector.rs).
    pub fn verify_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let token = self.ops.update(cx, |ops, cx| {
            let tok = ops.begin_op(game_id.clone(), mod_id.clone(), "verifying", "Verifying…");
            cx.notify();
            tok
        });
        let gid = game_id.clone();
        let mid = mod_id.clone();
        let rx =
            bridge::spawn_tokio(async move { engine.verify_mod_integrity(&gid, &mid, token).await });

        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                let _ = this.update(cx, |this, cx| {
                    this.ops.update(cx, |ops, cx| {
                        ops.finish_op(&mod_id);
                        cx.notify();
                    });
                    push_toast(
                        this.window_handle,
                        Notification::error("Verify task terminated unexpectedly.")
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
                let handle = this.window_handle;
                match res {
                    Ok(verify) => {
                        let key = AppModel::verify_result_key(&game_id, &mod_id);
                        let ok = verify.ok;
                        this.app.update(cx, |app, cx| {
                            app.verify_results.insert(key, verify);
                            cx.notify();
                        });
                        if ok {
                            push_toast(
                                handle,
                                Notification::success("All managed files match expected state.")
                                    .title("Integrity verified"),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        this.handle_app_error(&game_id, Some(&mod_id), err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    #[allow(dead_code)] // Consumed in Task 11 (inspector.rs).
    pub fn repair_mod(&mut self, game_id: String, mod_id: String, cx: &mut Context<Self>) {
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
                    push_toast(
                        this.window_handle,
                        Notification::error("Repair task terminated unexpectedly.")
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
                        this.handle_app_error(&game_id, Some(&mod_id), err, ErrorIntent::General, cx);
                    }
                }
            });
        })
        .detach();
    }

    #[allow(dead_code)] // Consumed in Task 11 (mod_list.rs).
    pub fn cancel_mod_op(&mut self, mod_id: String, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        engine.cancel_operation(&mod_id);
        self.ops.update(cx, |ops, cx| {
            ops.cancel_local(&mod_id);
            cx.notify();
        });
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
        let handle = self.window_handle;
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
                    push_toast(
                        handle,
                        Notification::error(err.to_string()).title("Failed to save theme"),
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
    }

    pub fn save_catalog_url(&mut self, url: String, cx: &mut Context<Self>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            push_toast(
                self.window_handle,
                Notification::warning("Catalog URL cannot be empty.").title("Invalid catalog URL"),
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
                    push_toast(
                        handle,
                        Notification::success("Catalog URL saved.").title("Settings updated"),
                        cx,
                    );
                    this.refresh_catalog(true, cx);
                }
                Err(err) => {
                    push_toast(
                        handle,
                        Notification::error(err.to_string()).title("Failed to save catalog URL"),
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
                        mod_id: target_id,
                        conflict_mod_id,
                        path,
                        message,
                    });
                    cx.notify();
                });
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
                    app.pending_dialog = Some(PendingDialog::FileLocked { path, message });
                    cx.notify();
                });
            }
            _ => {
                let title = match mod_id {
                    Some(id) => format!("Operation failed ({id})"),
                    None => match intent {
                        ErrorIntent::Enable => "Failed to enable mod".to_string(),
                        ErrorIntent::Disable => "Failed to disable mod".to_string(),
                        ErrorIntent::Uninstall { .. } => "Failed to uninstall mod".to_string(),
                        ErrorIntent::FolderSwitch { .. } => "Folder change failed".to_string(),
                        ErrorIntent::General => "Operation failed".to_string(),
                    },
                };
                push_toast(
                    self.window_handle,
                    Notification::error(message).title(title),
                    cx,
                );
            }
        }
    }

    fn render_title_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let palette = theme::shell_palette(cx);
        let app = self.app.read(cx);
        let (status_label, status_color, offline_icon) = match app.catalog_source {
            CatalogSource::Remote => ("Online", cx.theme().success, false),
            CatalogSource::Cache if app.offline_error.is_some() => {
                ("Offline cache", cx.theme().warning, true)
            }
            CatalogSource::Cache => ("Cached", cx.theme().muted_foreground, false),
            CatalogSource::None if app.catalog_loading => {
                ("Loading…", cx.theme().muted_foreground, false)
            }
            CatalogSource::None => ("Offline", cx.theme().muted_foreground, true),
        };

        TitleBar::new()
            .bg(palette.chrome_bg)
            .border_color(Hsla::transparent_black())
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .pr_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(IconName::Package)
                                    .small()
                                    .text_color(cx.theme().primary),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Rainstaller"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .px_2()
                            .py_0p5()
                            .rounded(cx.theme().radius)
                            .bg(palette.surface_subtle)
                            .border_1()
                            .border_color(cx.theme().border)
                            .when(offline_icon, |this| {
                                this.child(
                                    Icon::new(IconName::WifiOff)
                                        .xsmall()
                                        .text_color(status_color),
                                )
                            })
                            .when(!offline_icon, |this| {
                                this.child(div().size_1p5().rounded_full().bg(status_color))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(status_label),
                            ),
                    ),
            )
    }

    fn render_game_workspace(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let app = self.app.read(cx);
        let active_game_id = app.active_game().map(|g| g.id.clone());
        let counts = active_game_id
            .as_deref()
            .map(|id| app.counts_for_game(id))
            .unwrap_or_default();
        let filtered_len = active_game_id
            .as_deref()
            .map(|id| app.filtered_mods(id).len())
            .unwrap_or(0);
        let search_query = app.search_query.trim().to_string();
        let catalog_loading = app.catalog_loading;
        let palette = theme::shell_palette(cx);
        let muted_fg = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let border_color = cx.theme().border;
        let radius = cx.theme().radius;

        let summary_text = if catalog_loading && counts.all == 0 {
            "Loading catalog…".to_string()
        } else if active_game_id.is_none() {
            "No game selected yet.".to_string()
        } else if filtered_len == 0 && !search_query.is_empty() {
            format!("No mods match \"{search_query}\".")
        } else {
            format!("{filtered_len} of {} mods shown", counts.all)
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(game_header::render_game_header(view.clone(), app, cx))
            .child(mod_toolbar::render_mod_toolbar(
                view,
                app,
                &self.search_input,
                counts,
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_5()
                    .items_center()
                    .justify_center()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .px_5()
                            .py_4()
                            .items_center()
                            .rounded(radius)
                            .bg(palette.surface_card)
                            .border_1()
                            .border_color(border_color)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(summary_text),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child("Mod list view will be mounted here in Task 11."),
                            ),
                    ),
            )
    }

    fn render_settings_workspace(&self, cx: &Context<Self>) -> impl IntoElement {
        let palette = theme::shell_palette(cx);
        let app = self.app.read(cx);
        let current_pref = app.theme_pref;
        let requested = app.requested_backdrop;
        let effective = app.effective_backdrop;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border_color = cx.theme().border;
        let radius = cx.theme().radius;
        let save_view = cx.entity();

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .child(
                h_flex()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(border_color)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child("Settings"),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_5()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_3()
                            .p_4()
                            .rounded(radius)
                            .bg(palette.surface_card)
                            .border_1()
                            .border_color(border_color)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Appearance"),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(div().text_sm().text_color(muted_fg).child("Theme"))
                                    .child(h_flex().gap_1().children(
                                        [
                                            ThemePreference::System,
                                            ThemePreference::Light,
                                            ThemePreference::Dark,
                                        ]
                                        .into_iter()
                                        .map(|pref| {
                                            let active = pref == current_pref;
                                            let view = cx.entity();
                                            let btn = Button::new(SharedString::from(format!(
                                                "settings-theme-{}",
                                                pref.label()
                                            )))
                                            .small()
                                            .label(pref.label())
                                            .on_click(move |_, window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.set_theme_preference(pref, window, cx);
                                                });
                                            });
                                            if active { btn.primary() } else { btn.outline() }
                                        }),
                                    )),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        div().text_sm().text_color(muted_fg).child(
                                            if effective == requested {
                                                "Backdrop".to_string()
                                            } else {
                                                format!("Backdrop ({} fallback)", effective.label())
                                            },
                                        ),
                                    )
                                    .child(h_flex().gap_1().children(
                                        [
                                            BackdropMode::Mica,
                                            BackdropMode::MicaAlt,
                                            BackdropMode::Solid,
                                        ]
                                        .into_iter()
                                        .map(|mode| {
                                            let active = mode == requested;
                                            let view = cx.entity();
                                            let btn = Button::new(SharedString::from(format!(
                                                "settings-backdrop-{}",
                                                mode.label()
                                            )))
                                            .small()
                                            .label(mode.label())
                                            .on_click(move |_, window, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.set_backdrop_mode(mode, window, cx);
                                                });
                                            });
                                            if active { btn.primary() } else { btn.outline() }
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_3()
                            .p_4()
                            .rounded(radius)
                            .bg(palette.surface_card)
                            .border_1()
                            .border_color(border_color)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("Catalog"),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.catalog_url_input).small()))
                                    .child(
                                        Button::new("save-catalog-url")
                                            .primary()
                                            .small()
                                            .label("Save")
                                            .on_click(move |_, _, cx| {
                                                save_view.update(cx, |this, cx| {
                                                    let url = this
                                                        .catalog_url_input
                                                        .read(cx)
                                                        .value()
                                                        .to_string();
                                                    this.save_catalog_url(url, cx);
                                                });
                                            }),
                                    ),
                            ),
                    ),
            )
    }
}

impl Render for RainstallerWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::shell_palette(cx);
        let view = cx.entity();
        let active_view = self.app.read(cx).active_view;
        let sidebar_el = {
            let app = self.app.read(cx);
            let ops = self.ops.read(cx);
            sidebar::render_sidebar(view, app, ops, cx)
        };

        let content_body = match active_view {
            WorkspaceView::Game => self.render_game_workspace(cx).into_any_element(),
            WorkspaceView::Settings => self.render_settings_workspace(cx).into_any_element(),
        };

        let content_sheet = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_hidden()
            .rounded_tl(cx.theme().radius_lg)
            .border_t_1()
            .border_l_1()
            .border_color(palette.sheet_border)
            .bg(palette.sheet_bg)
            .child(content_body);

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context(APP_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &RefreshCatalog, _, cx| {
                this.refresh_catalog(true, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings(cx);
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.app.update(cx, |app, cx| {
                    app.active_view = WorkspaceView::Game;
                    cx.notify();
                });
                this.search_input.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                if let Some(id) = this.active_dialog_id.take() {
                    window.close_dialog_by_id(id, cx);
                    this.app.update(cx, |app, cx| {
                        app.pending_dialog = None;
                        cx.notify();
                    });
                    return;
                }
                let had_pending_or_inspector = {
                    let app = this.app.read(cx);
                    app.pending_dialog.is_some() || app.inspector_open
                };
                if had_pending_or_inspector {
                    this.app.update(cx, |app, cx| {
                        app.pending_dialog = None;
                        app.inspector_open = false;
                        cx.notify();
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.toggle_sidebar(cx);
            }))
            .bg(palette.chrome_bg)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .child(sidebar_el)
                    .child(content_sheet),
            )
    }
}
