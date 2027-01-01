use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use gpui_kit::{Context, PathPromptOptions, Window};
use rainstaller_core::{AppError, ConfigPatch, GameLaunchOptions, LaunchMode, LaunchOutcome};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge,
    state::{AppModel, LaunchOptionsDialogState},
    toasts::Toast,
};

use super::{RainstallerWindow, cleared_mods_message, fetch_game_snapshot, mod_ops::ErrorIntent};

impl RainstallerWindow {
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
                            app.set_game_state(game_id.clone(), gs);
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
                            app.set_game_state(game_id.clone(), gs);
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
                                app.set_game_state(game_id.clone(), gs);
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

    pub fn open_mod_config_file(
        &mut self,
        game_dir: PathBuf,
        rel_path: String,
        cx: &mut Context<Self>,
    ) {
        let engine = self.engine(cx);
        let rx =
            bridge::spawn_tokio(async move { engine.open_config_file(game_dir, rel_path).await });
        cx.spawn(async move |this, cx| {
            let Ok(Err(err)) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.push_toast(
                    Toast::error(err.to_string()).title("Failed to open config file"),
                    cx,
                );
            });
        })
        .detach();
    }

    pub fn reveal_mod_file(&mut self, game_dir: PathBuf, rel_path: String, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let rx =
            bridge::spawn_tokio(async move { engine.reveal_in_explorer(game_dir, rel_path).await });
        cx.spawn(async move |this, cx| {
            let Ok(Err(err)) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.push_toast(
                    Toast::error(err.to_string()).title("Failed to show file in Explorer"),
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
        let window_handle = self.window_handle;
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
            let launched = matches!(res, Ok(LaunchOutcome::DirectExe) | Ok(LaunchOutcome::Steam));
            let needs_choice = matches!(res, Ok(LaunchOutcome::NeedsLaunchChoice));
            let _ = this.update(cx, |this, cx| {
                if let Some((folder, state, _)) = refreshed {
                    this.app.update(cx, |app, cx| {
                        app.game_folders.insert(game_id.clone(), folder);
                        if let Some(gs) = state {
                            app.set_game_state(game_id.clone(), gs);
                        }
                        cx.notify();
                    });
                }
                match res {
                    Ok(LaunchOutcome::DirectExe) => {
                        this.push_toast(Toast::info(format!("Launching {game_name}…")), cx);
                    }
                    Ok(LaunchOutcome::Steam) => {
                        this.push_toast(
                            Toast::info(format!("Launching {game_name} via Steam…")),
                            cx,
                        );
                    }
                    Ok(LaunchOutcome::NeedsLaunchChoice) => {
                        this.ops.update(cx, |ops, cx| {
                            ops.finish_launching(&game_id);
                            cx.notify();
                        });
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
            if needs_choice {
                let this_for_dialog = this.clone();
                let gid_for_dialog = game_id.clone();
                let _ = window_handle.update(cx, |_, window, cx| {
                    let _ = this_for_dialog.update(cx, |this, cx| {
                        if !this.open_launch_options_dialog(gid_for_dialog, true, window, cx) {
                            this.push_toast(
                                Toast::info(
                                    "Close the open dialog, then click Play again to choose how to launch this game.",
                                ),
                                cx,
                            );
                        }
                    });
                });
            }
            if launched {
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

    pub fn open_launch_options_dialog(
        &mut self,
        game_id: String,
        first_run_prompt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let blocked = self.ops.read(cx).is_launch_options_saving(&game_id) || {
            let app = self.app.read(cx);
            if app.launch_options_dialog.as_ref().is_some_and(|d| d.saving)
                || app
                    .import_loadout_dialog
                    .as_ref()
                    .is_some_and(|d| d.applying)
                || app.update_dialog.as_ref().is_some_and(|mode| {
                    !crate::update_dialog::is_update_dialog_closable(mode, &app.app_update_status)
                })
            {
                true
            } else {
                first_run_prompt && app.is_dialog_open()
            }
        };
        if blocked {
            return false;
        }

        self.close_context_menu(window, cx);
        self.launch_options_probe_seq = self.launch_options_probe_seq.wrapping_add(1);
        let probe_seq = self.launch_options_probe_seq;
        let (engine, game_name, has_steam_app_id, current_opts) = {
            let app = self.app.read(cx);
            let game = app.games().iter().find(|g| g.id == game_id);
            let name = game
                .map(|g| g.name.clone())
                .unwrap_or_else(|| game_id.clone());
            let has_steam = game.is_some_and(|g| g.detect.steam_app_id.is_some_and(|id| id > 0));
            let opts = app
                .config
                .game_launch_options
                .get(&game_id)
                .cloned()
                .unwrap_or_default();
            (app.engine.clone(), name, has_steam, opts)
        };

        let initial_mode = if first_run_prompt {
            LaunchMode::Direct
        } else {
            crate::launch_options_dialog::normalize_launch_mode(current_opts.mode, has_steam_app_id)
        };
        let initial_steam_managed = if first_run_prompt || !has_steam_app_id {
            Some(false)
        } else {
            None
        };
        let args_text = current_opts.args;

        self.launch_args_input.update(cx, |input, cx| {
            input.set_value(args_text.clone(), window, cx);
        });
        self.app.update(cx, |app, cx| {
            app.pending_dialog = None;
            app.import_loadout_dialog = None;
            app.update_dialog = None;
            app.launch_options_dialog = Some(LaunchOptionsDialogState {
                game_id: game_id.clone(),
                game_name,
                has_steam_app_id,
                steam_managed: initial_steam_managed,
                mode: initial_mode,
                args_text,
                first_run_prompt,
                saving: false,
                probe_seq,
            });
            cx.notify();
        });

        if initial_steam_managed.is_none() {
            let gid_probe = game_id.clone();
            let rx =
                bridge::spawn_tokio(async move { engine.is_game_steam_managed(&gid_probe).await });
            cx.spawn(async move |this, cx| {
                let Ok(managed) = rx.recv().await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    this.app.update(cx, |app, cx| {
                        if let Some(dlg) = app.launch_options_dialog.as_mut()
                            && dlg.probe_seq == probe_seq
                            && dlg.game_id == game_id
                        {
                            dlg.steam_managed = Some(managed);
                            cx.notify();
                        }
                    });
                });
            })
            .detach();
        }
        true
    }

    pub fn dismiss_launch_options_dialog(&mut self, cx: &mut Context<Self>) {
        if self
            .app
            .read(cx)
            .launch_options_dialog
            .as_ref()
            .is_some_and(|d| d.saving)
        {
            return;
        }
        self.app.update(cx, |app, cx| {
            if app.launch_options_dialog.take().is_some() {
                cx.notify();
            }
        });
    }

    pub fn set_launch_options_mode(&mut self, mode: LaunchMode, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if let Some(dlg) = app.launch_options_dialog.as_mut()
                && !dlg.saving
                && dlg.mode != mode
            {
                dlg.mode = mode;
                cx.notify();
            }
        });
    }

    pub fn on_launch_args_input_changed(&mut self, value: String, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| {
            if let Some(dlg) = app.launch_options_dialog.as_mut()
                && !dlg.saving
                && dlg.args_text != value
            {
                dlg.args_text = value;
                cx.notify();
            }
        });
    }

    pub fn save_launch_options(&mut self, launch_after: bool, cx: &mut Context<Self>) {
        let Some((engine, game_id, opts)) = ({
            let app = self.app.read(cx);
            app.launch_options_dialog.as_ref().and_then(|dlg| {
                if !crate::launch_options_dialog::can_save_launch_options(dlg) {
                    return None;
                }
                if launch_after && !app.can_play_game(&dlg.game_id, self.ops.read(cx)) {
                    return None;
                }
                Some((
                    app.engine.clone(),
                    dlg.game_id.clone(),
                    GameLaunchOptions {
                        mode: dlg.mode,
                        args: dlg.args_text.trim().to_string(),
                    },
                ))
            })
        }) else {
            return;
        };

        self.app.update(cx, |app, cx| {
            if let Some(dlg) = app.launch_options_dialog.as_mut() {
                dlg.saving = true;
                cx.notify();
            }
        });

        let mut map = BTreeMap::new();
        map.insert(game_id.clone(), Some(opts));
        let patch = ConfigPatch {
            game_launch_options: Some(map),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let res = rx.recv().await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(Ok(updated_cfg)) => {
                    this.app.update(cx, |app, cx| {
                        app.config = updated_cfg;
                        app.launch_options_dialog = None;
                        cx.notify();
                    });
                    if launch_after {
                        this.launch_game(game_id, cx);
                    }
                }
                Ok(Err(err)) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(dlg) = app.launch_options_dialog.as_mut() {
                            dlg.saving = false;
                            cx.notify();
                        }
                    });
                    this.push_toast(
                        Toast::error(err.to_string()).title("Failed to save launch options"),
                        cx,
                    );
                }
                Err(_) => {
                    this.app.update(cx, |app, cx| {
                        if let Some(dlg) = app.launch_options_dialog.as_mut() {
                            dlg.saving = false;
                            cx.notify();
                        }
                    });
                    this.push_toast(
                        Toast::error("Save task terminated unexpectedly.")
                            .title("Failed to save launch options"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn set_game_launch_mode(
        &mut self,
        game_id: String,
        mode: LaunchMode,
        cx: &mut Context<Self>,
    ) {
        if self.ops.read(cx).is_launch_options_saving(&game_id) {
            return;
        }
        self.ops.update(cx, |ops, cx| {
            ops.mark_launch_options_saving(&game_id);
            cx.notify();
        });
        let (engine, existing_args) = {
            let app = self.app.read(cx);
            let args = app
                .config
                .game_launch_options
                .get(&game_id)
                .map(|o| o.args.clone())
                .unwrap_or_default();
            (app.engine.clone(), args)
        };
        let mut map = BTreeMap::new();
        map.insert(
            game_id.clone(),
            Some(GameLaunchOptions {
                mode,
                args: existing_args,
            }),
        );
        let patch = ConfigPatch {
            game_launch_options: Some(map),
            ..ConfigPatch::default()
        };
        let rx = bridge::spawn_tokio(async move { engine.update_settings(patch).await });
        cx.spawn(async move |this, cx| {
            let res = rx.recv().await;
            let _ = this.update(cx, |this, cx| {
                this.ops.update(cx, |ops, cx| {
                    ops.clear_launch_options_saving(&game_id);
                    cx.notify();
                });
                match res {
                    Ok(Ok(updated_cfg)) => {
                        this.app.update(cx, |app, cx| {
                            app.config = updated_cfg;
                            cx.notify();
                        });
                    }
                    Ok(Err(err)) => {
                        this.push_toast(
                            Toast::error(err.to_string()).title("Failed to update launch mode"),
                            cx,
                        );
                    }
                    Err(_) => {
                        this.push_toast(
                            Toast::error("Save task terminated unexpectedly.")
                                .title("Failed to update launch mode"),
                            cx,
                        );
                    }
                }
            });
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
}
