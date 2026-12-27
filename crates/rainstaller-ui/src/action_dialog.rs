use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    App, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
    component::{
        ActiveTheme as _, WindowExt as _,
        checkbox::Checkbox,
        dialog::{DialogEntrance, DialogFooter, DialogId},
        h_flex,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};

use crate::{
    controls::{self, Tone},
    state::PendingDialog,
    theme,
    window::RainstallerWindow,
};

/// Synchronize the window's overlay dialog with `AppModel::pending_dialog`.
pub fn sync_pending_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let (has_pending, active_id) = {
        let win = window_entity.read(cx);
        (
            win.app.read(cx).pending_dialog.is_some(),
            win.active_dialog_id,
        )
    };

    if has_pending && active_id.is_none() {
        let id = open_pending_dialog(window_entity.clone(), window, cx);
        window_entity.update(cx, |this, _| {
            this.active_dialog_id = Some(id);
        });
    } else if !has_pending && let Some(id) = active_id {
        window_entity.update(cx, |this, _| {
            this.active_dialog_id = None;
        });
        window.close_dialog_by_id(id, cx);
    }
}

/// Open the current `PendingDialog` via `WindowExt::open_dialog`.
///
/// The builder closure never creates entities (`cx.new(...)`) and reads the live
/// `PendingDialog` snapshot on every rebuild.
pub fn open_pending_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let opened_id_slot: Rc<Cell<Option<DialogId>>> = Rc::new(Cell::new(None));
    let on_close_slot = Rc::clone(&opened_id_slot);
    let render_id_slot = Rc::clone(&opened_id_slot);
    let snapshot: Rc<RefCell<Option<PendingDialog>>> = Rc::new(RefCell::new(
        window_entity.read(cx).app.read(cx).pending_dialog.clone(),
    ));
    let snapshot_for_render = Rc::clone(&snapshot);
    let close_entity = window_entity.clone();
    let render_entity = window_entity;

    let id = window.open_dialog(cx, move |dialog, _, cx| {
        let p = theme::shell_palette(cx);
        let mono_family = cx.theme().mono_font_family.clone();

        let (active_id, live_pending) = {
            let win = render_entity.read(cx);
            (win.active_dialog_id, win.app.read(cx).pending_dialog.clone())
        };
        let expected_id = render_id_slot.get();
        let pending = if expected_id.is_some()
            && active_id == expected_id
            && let Some(live) = live_pending
        {
            *snapshot_for_render.borrow_mut() = Some(live.clone());
            Some(live)
        } else {
            snapshot_for_render.borrow().clone()
        };
        let on_close_entity = close_entity.clone();
        let on_close_id = Rc::clone(&on_close_slot);

        let base = dialog
            .width(px(480.0))
            .centered()
            .bg(p.flyout)
            .border_color(p.stroke_strong)
            .rounded(theme::RADIUS_SURFACE)
            .shadow(controls::flyout_shadow(p.is_dark))
            .text_size(px(13.0))
            .entrance(DialogEntrance::FadeSlide)
            .overlay_closable(true)
            .keyboard(true)
            .on_close(move |_, _, cx| {
                let expected_id = on_close_id.get();
                on_close_entity.update(cx, |this, cx| {
                    if expected_id.is_some() && this.active_dialog_id != expected_id {
                        return;
                    }
                    this.active_dialog_id = None;
                    this.app.update(cx, |app, cx| {
                        if app.pending_dialog.is_some() {
                            app.pending_dialog = None;
                            cx.notify();
                        }
                    });
                });
            });

        let Some(pending) = pending else {
            return base.title("");
        };

        let dismiss_entity = render_entity.clone();
        let cancel_btn = move |id: &'static str, label: &'static str| {
            let entity = dismiss_entity.clone();
            controls::button(id, label, None, Tone::Plain, false, false, &p).on_click(
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.dismiss_pending_dialog(cx);
                    });
                },
            )
        };

        let resolve_name = |game_id: &str, mod_id: &str| -> String {
            render_entity
                .read(cx)
                .app
                .read(cx)
                .mod_display_name(game_id, mod_id)
        };

        match pending {
            PendingDialog::DependentDisable {
                game_id,
                mod_id,
                mod_name,
                dependents,
                message,
            } => {
                let names: Vec<String> = dependents
                    .iter()
                    .map(|dep_id| resolve_name(&game_id, dep_id))
                    .collect();
                let total = dependents.len() + 1;
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_mid = mod_id.clone();

                base.title(format!("Disable {mod_name} and dependents?"))
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).text_color(p.muted).child(
                                if message.trim().is_empty() {
                                    "The following enabled mods depend on it and will also be disabled:"
                                        .to_string()
                                } else {
                                    message
                                },
                            ))
                            .child(render_name_list("dlg-dep-disable-list", &names, &p)),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(cancel_btn("dlg-cancel-dep-disable", "Cancel"))
                            .child(
                                controls::button(
                                    "dlg-confirm-dep-disable",
                                    format!("Disable all {total}"),
                                    None,
                                    Tone::Danger,
                                    false,
                                    false,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = confirm_gid.clone();
                                    let mid = confirm_mid.clone();
                                    confirm_entity.update(cx, |this, cx| {
                                        this.dismiss_pending_dialog(cx);
                                        this.toggle_mod(gid, mid, false, true, cx);
                                    });
                                }),
                            ),
                    )
            }
            PendingDialog::DependentUninstall {
                game_id,
                mod_id,
                mod_name,
                dependents,
                remove_modified_configs,
                message,
            } => {
                let names: Vec<String> = dependents
                    .iter()
                    .map(|dep_id| resolve_name(&game_id, dep_id))
                    .collect();
                let total = dependents.len() + 1;
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_mid = mod_id.clone();

                base.title(format!("Uninstall {mod_name} and dependents?"))
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).text_color(p.muted).child(
                                if message.trim().is_empty() {
                                    "The following installed mods depend on it and will also be uninstalled:"
                                        .to_string()
                                } else {
                                    message
                                },
                            ))
                            .child(render_name_list("dlg-dep-uninstall-list", &names, &p))
                            .when(remove_modified_configs, |this| {
                                this.child(
                                    div()
                                        .p(px(10.0))
                                        .rounded(theme::RADIUS_CARD)
                                        .bg(p.banner_warning_bg)
                                        .border_1()
                                        .border_color(p.banner_warning_border)
                                        .text_size(px(12.0))
                                        .text_color(p.banner_warning_fg)
                                        .child("Modified config files for these mods will also be deleted."),
                                )
                            }),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(cancel_btn("dlg-cancel-dep-uninstall", "Cancel"))
                            .child(
                                controls::button(
                                    "dlg-confirm-dep-uninstall",
                                    format!("Uninstall all {total}"),
                                    None,
                                    Tone::Danger,
                                    false,
                                    false,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = confirm_gid.clone();
                                    let mid = confirm_mid.clone();
                                    confirm_entity.update(cx, |this, cx| {
                                        this.dismiss_pending_dialog(cx);
                                        this.confirm_uninstall_mod(
                                            gid,
                                            mid,
                                            true,
                                            remove_modified_configs,
                                            cx,
                                        );
                                    });
                                }),
                            ),
                    )
            }
            PendingDialog::MissingDepsEnable {
                game_id,
                mod_id,
                mod_name,
                missing_deps,
                disabled_deps,
                not_installed_deps,
                message,
            } => {
                let disabled_names: Vec<String> = disabled_deps
                    .iter()
                    .map(|dep_id| resolve_name(&game_id, dep_id))
                    .collect();
                let not_installed_names: Vec<String> = not_installed_deps
                    .iter()
                    .map(|dep_id| resolve_name(&game_id, dep_id))
                    .collect();
                let fallback_names: Vec<String> =
                    if disabled_names.is_empty() && not_installed_names.is_empty() {
                        missing_deps
                            .iter()
                            .map(|dep_id| resolve_name(&game_id, dep_id))
                            .collect()
                    } else {
                        Vec::new()
                    };
                let can_enable_all = not_installed_deps.is_empty();
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_mid = mod_id.clone();

                base.title("Enable required dependencies?")
                    .child(
                        v_flex()
                            .gap(px(12.0))
                            .child(div().text_size(px(13.0)).text_color(p.muted).child(
                                if message.trim().is_empty() {
                                    format!("{mod_name} requires the following dependencies to be enabled first.")
                                } else {
                                    message
                                },
                            ))
                            .when(!disabled_names.is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(theme::LABEL_WEIGHT)
                                                .text_color(p.ink)
                                                .child("Disabled (will be enabled)"),
                                        )
                                        .child(render_name_list(
                                            "dlg-missing-disabled-list",
                                            &disabled_names,
                                            &p,
                                        )),
                                )
                            })
                            .when(!not_installed_names.is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(theme::LABEL_WEIGHT)
                                                .text_color(p.warning)
                                                .child("Not installed"),
                                        )
                                        .child(render_tinted_list(
                                            "dlg-missing-uninstalled-list",
                                            &not_installed_names,
                                            p.banner_warning_bg,
                                            p.banner_warning_border,
                                            p.banner_warning_fg,
                                        )),
                                )
                            })
                            .when(!fallback_names.is_empty(), |this| {
                                this.child(render_name_list(
                                    "dlg-missing-fallback-list",
                                    &fallback_names,
                                    &p,
                                ))
                            }),
                    )
                    .footer(if can_enable_all {
                        DialogFooter::new()
                            .child(cancel_btn("dlg-cancel-missing-deps", "Cancel"))
                            .child(
                                controls::button(
                                    "dlg-enable-all-deps",
                                    "Enable all",
                                    None,
                                    Tone::Accent,
                                    false,
                                    false,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = confirm_gid.clone();
                                    let mid = confirm_mid.clone();
                                    confirm_entity.update(cx, |this, cx| {
                                        this.dismiss_pending_dialog(cx);
                                        this.toggle_mod(gid, mid, true, true, cx);
                                    });
                                }),
                            )
                    } else {
                        DialogFooter::new().child(cancel_btn("dlg-close-missing-deps", "Close"))
                    })
            }
            PendingDialog::Conflict {
                mod_id,
                conflict_mod_id,
                path,
                message,
            } => {
                let owner_name = render_entity
                    .read(cx)
                    .app
                    .read(cx)
                    .selected_game_id
                    .as_deref()
                    .map(|gid| resolve_name(gid, &conflict_mod_id))
                    .unwrap_or_else(|| conflict_mod_id.clone());
                let target_name = render_entity
                    .read(cx)
                    .app
                    .read(cx)
                    .selected_game_id
                    .as_deref()
                    .map(|gid| resolve_name(gid, &mod_id))
                    .unwrap_or_else(|| mod_id.clone());

                base.title("File conflict detected")
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).text_color(p.muted).child(
                                if message.trim().is_empty() {
                                    format!("{target_name} conflicts with {owner_name}.")
                                } else {
                                    message
                                },
                            ))
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .p(px(10.0))
                                    .rounded(theme::RADIUS_CARD)
                                    .bg(p.layer)
                                    .border_1()
                                    .border_color(p.stroke)
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(p.muted)
                                                    .child("Owned by:"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(theme::LABEL_WEIGHT)
                                                    .text_color(p.ink)
                                                    .child(owner_name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_family.clone())
                                            .text_size(px(12.0))
                                            .text_color(p.ink)
                                            .child(path),
                                    ),
                            ),
                    )
                    .footer(DialogFooter::new().child(cancel_btn("dlg-close-conflict", "Close")))
            }
            PendingDialog::UninstallConfirm {
                game_id,
                mod_id,
                mod_name,
                modified_configs,
                remove_modified_configs,
            } => {
                let toggle_entity = render_entity.clone();
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_mid = mod_id.clone();

                base.title(format!("Uninstall {mod_name}?"))
                    .child(
                        v_flex()
                            .gap(px(12.0))
                            .child(
                                div().text_size(px(13.0)).text_color(p.muted).child(
                                    "Files installed by this mod will be removed and any backed-up originals will be restored.",
                                ),
                            )
                            .when(!modified_configs.is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            Checkbox::new("uninstall-remove-configs")
                                                .checked(remove_modified_configs)
                                                .label("Also delete modified config files")
                                                .on_change(move |checked, window, cx| {
                                                    let next = *checked;
                                                    toggle_entity.update(cx, |this, cx| {
                                                        this.app.update(cx, |app, cx| {
                                                            if let Some(
                                                                PendingDialog::UninstallConfirm {
                                                                    remove_modified_configs,
                                                                    ..
                                                                },
                                                            ) = app.pending_dialog.as_mut()
                                                            {
                                                                *remove_modified_configs = next;
                                                                cx.notify();
                                                            }
                                                        });
                                                    });
                                                    window.refresh();
                                                }),
                                        )
                                        .child(
                                            v_flex()
                                                .id("dlg-uninstall-modified-configs")
                                                .max_h(px(200.0))
                                                .overflow_y_scrollbar()
                                                .gap(px(4.0))
                                                .p(px(10.0))
                                                .rounded(theme::RADIUS_CARD)
                                                .bg(p.banner_warning_bg)
                                                .border_1()
                                                .border_color(p.banner_warning_border)
                                                .children(modified_configs.iter().map(|path| {
                                                    div()
                                                        .font_family(mono_family.clone())
                                                        .text_size(px(12.0))
                                                        .text_color(p.banner_warning_fg)
                                                        .child(path.clone())
                                                })),
                                        ),
                                )
                            }),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(cancel_btn("dlg-cancel-uninstall", "Cancel"))
                            .child(
                                controls::button(
                                    "dlg-confirm-uninstall",
                                    "Uninstall",
                                    None,
                                    Tone::Danger,
                                    false,
                                    false,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = confirm_gid.clone();
                                    let mid = confirm_mid.clone();
                                    confirm_entity.update(cx, |this, cx| {
                                        this.dismiss_pending_dialog(cx);
                                        this.confirm_uninstall_mod(
                                            gid,
                                            mid,
                                            false,
                                            remove_modified_configs,
                                            cx,
                                        );
                                    });
                                }),
                            ),
                    )
            }
            PendingDialog::FolderSwitch {
                game_id,
                deployed_root,
                target_path,
                message,
            } => {
                let current_text = deployed_root
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Unknown deployed folder".to_string());
                let target_text = target_path
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Default detected folder".to_string());
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_target = target_path.clone();

                base.title("Enabled mods in current folder")
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(div().text_size(px(13.0)).text_color(p.muted).child(
                                if message.trim().is_empty() {
                                    "Disable enabled mods in the current folder before switching to the new folder."
                                        .to_string()
                                } else {
                                    message
                                },
                            ))
                            .child(
                                v_flex()
                                    .gap(px(8.0))
                                    .p(px(10.0))
                                    .rounded(theme::RADIUS_CARD)
                                    .bg(p.layer)
                                    .border_1()
                                    .border_color(p.stroke)
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(p.muted)
                                                    .child("Current folder"),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono_family.clone())
                                                    .text_size(px(12.0))
                                                    .text_color(p.ink)
                                                    .child(current_text),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(p.muted)
                                                    .child("Target folder"),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono_family.clone())
                                                    .text_size(px(12.0))
                                                    .text_color(p.ink)
                                                    .child(target_text),
                                            ),
                                    ),
                            ),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(cancel_btn("dlg-cancel-folder-switch", "Cancel"))
                            .child(
                                controls::button(
                                    "dlg-confirm-folder-switch",
                                    "Disable mods & switch folder",
                                    None,
                                    Tone::Accent,
                                    false,
                                    false,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = confirm_gid.clone();
                                    let target = confirm_target.clone();
                                    confirm_entity.update(cx, |this, cx| {
                                        this.dismiss_pending_dialog(cx);
                                        this.confirm_folder_switch(gid, target, cx);
                                    });
                                }),
                            ),
                    )
            }
            PendingDialog::UnmanagedNotice { title, notices } => {
                let got_it_entity = render_entity.clone();
                base.title(title)
                    .child(render_name_list("dlg-unmanaged-list", &notices, &p))
                    .footer(
                        DialogFooter::new().child(
                            controls::button(
                                "dlg-unmanaged-ok",
                                "OK",
                                None,
                                Tone::Accent,
                                false,
                                false,
                                &p,
                            )
                            .on_click(move |_, _, cx| {
                                got_it_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                });
                            }),
                        ),
                    )
            }
            PendingDialog::FileLocked { path, message } => base
                .title("File is in use")
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(p.muted)
                                .child("Close the game and try again."),
                        )
                        .when(!message.trim().is_empty(), |this| {
                            this.child(div().text_size(px(12.0)).text_color(p.muted).child(message))
                        })
                        .child(
                            div()
                                .p(px(10.0))
                                .rounded(theme::RADIUS_CARD)
                                .bg(p.layer)
                                .border_1()
                                .border_color(p.stroke)
                                .font_family(mono_family.clone())
                                .text_size(px(12.0))
                                .text_color(p.ink)
                                .child(SharedString::from(path.to_string_lossy().into_owned())),
                        ),
                )
                .footer(DialogFooter::new().child(cancel_btn("dlg-close-file-locked", "Close"))),
        }
    });

    opened_id_slot.set(Some(id));
    id
}

fn render_name_list(
    id: &'static str,
    items: &[String],
    p: &theme::ShellPalette,
) -> impl IntoElement {
    render_tinted_list(id, items, p.layer, p.stroke, p.ink)
}

fn render_tinted_list(
    id: &'static str,
    items: &[String],
    bg: Hsla,
    border_color: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    v_flex()
        .id(id)
        .max_h(px(200.0))
        .overflow_y_scrollbar()
        .gap(px(4.0))
        .p(px(10.0))
        .rounded(theme::RADIUS_CARD)
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .children(items.iter().map(|entry| {
            div()
                .text_size(px(12.0))
                .text_color(fg)
                .child(entry.clone())
        }))
}
