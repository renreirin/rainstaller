use std::time::Duration;

use gpui_kit::{ClipboardItem, Context};
use rainstaller_core::{
    APP_VERSION, AppError, AppUpdateStatus, AppliedUpdate, ConfigPatch, UpdateInfo,
};
use tokio_util::sync::CancellationToken;

use crate::{
    bridge,
    controls::Tone,
    state::{self, UpdateDialogMode},
    status_bar,
    toasts::Toast,
};

use super::RainstallerWindow;

impl RainstallerWindow {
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
            app.clear_dismissible_launch_options();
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

    pub(super) fn apply_app_update_status(
        &mut self,
        status: AppUpdateStatus,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn start_download_app_update(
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
}
