use std::{path::PathBuf, time::Duration};

use gpui_kit::{Context, PathPromptOptions, Window};
use rainstaller_core::{AppError, LaunchOutcome};
use tokio_util::sync::CancellationToken;

use crate::{bridge, state::AppModel, toasts::Toast};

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
                            app.set_game_state(game_id.clone(), gs);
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
}
