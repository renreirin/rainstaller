use std::path::PathBuf;

use gpui_kit::Context;
use rainstaller_core::AppError;
use tokio_util::sync::CancellationToken;

use crate::{
    bridge,
    state::{AppModel, PendingDialog},
    toasts::Toast,
};

use super::{RainstallerWindow, cleared_mods_message};

#[derive(Clone, Debug)]
pub(super) enum ErrorIntent {
    General,
    Disable,
    Uninstall { remove_modified_configs: bool },
    Enable,
    FolderSwitch { target_path: Option<PathBuf> },
}

impl RainstallerWindow {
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
                                app.clear_dismissible_launch_options();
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
                        app.clear_dismissible_launch_options();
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

    pub(super) fn handle_app_error(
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
                    app.clear_dismissible_launch_options();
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
                    app.clear_dismissible_launch_options();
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
                    app.clear_dismissible_launch_options();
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
                    app.clear_dismissible_launch_options();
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
                    app.clear_dismissible_launch_options();
                    app.pending_dialog = Some(PendingDialog::FileLocked {
                        game_id: game_id.to_string(),
                        path,
                        message,
                    });
                    cx.notify();
                });
            }
            AppError::GameRunning {
                game_id: err_gid,
                executable,
                pid,
            } => {
                let target_gid = if err_gid.is_empty() {
                    game_id.to_string()
                } else {
                    err_gid
                };
                let game_name = self
                    .app
                    .read(cx)
                    .games()
                    .iter()
                    .find(|g| g.id == target_gid)
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| target_gid.clone());
                self.app.update(cx, |app, cx| {
                    if app
                        .import_loadout_dialog
                        .as_ref()
                        .is_some_and(|d| !d.applying)
                    {
                        app.import_loadout_dialog = None;
                    }
                    app.clear_dismissible_launch_options();
                    app.pending_dialog = Some(PendingDialog::GameRunning {
                        game_id: target_gid,
                        game_name,
                        executable,
                        pid,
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
}
