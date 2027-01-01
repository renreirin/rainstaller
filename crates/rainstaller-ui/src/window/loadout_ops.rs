use gpui_kit::{ClipboardItem, Context, Focusable as _, Window};
use rainstaller_core::{AppError, GameState};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge, loadout_dialog,
    state::{self, PendingDialog, WorkspaceView},
    toasts::Toast,
};

use super::RainstallerWindow;

impl RainstallerWindow {
    pub fn copy_game_loadout(&mut self, game_id: String, cx: &mut Context<Self>) {
        let result = {
            let app = self.app.read(cx);
            let game_name = app
                .games()
                .iter()
                .find(|g| g.id == game_id)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| game_id.clone());
            match app.catalog() {
                Some(cat) => {
                    let default_gs = GameState::default();
                    let gs = app.game_state(&game_id).unwrap_or(&default_gs);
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

    pub fn try_paste_loadout_from_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loadout_apply_cancel.is_some() {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if !rainstaller_core::looks_like_loadout_code(&text) {
            return;
        }
        let trimmed = text.trim().to_string();
        self.open_import_loadout_dialog(window, cx);
        self.loadout_code_input.update(cx, |input, cx| {
            input.set_value(trimmed.clone(), window, cx);
        });
        self.on_loadout_input_changed(trimmed, cx);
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
            match (decoded, app.catalog()) {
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
                    Err(AppError::GameRunning {
                        game_id: err_gid,
                        executable,
                        pid,
                    }) => {
                        this.reload_game_state(target_game_id, cx);
                        let target_gid = if err_gid.is_empty() {
                            switch_game_id.clone()
                        } else {
                            err_gid
                        };
                        let running_name = game_name.clone();
                        this.app.update(cx, |app, cx| {
                            app.import_loadout_dialog = None;
                            app.pending_dialog = Some(PendingDialog::GameRunning {
                                game_id: target_gid,
                                game_name: running_name,
                                executable,
                                pid,
                            });
                            cx.notify();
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
}
