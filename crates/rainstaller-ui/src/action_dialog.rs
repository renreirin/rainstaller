use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{
    App, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::Button as BaseButton,
    component::{
        ActiveTheme as _, Icon, WindowExt as _, checkbox::Checkbox, dialog::DialogId, h_flex,
        scroll::ScrollableElement as _, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::GameState;

use crate::{
    controls::{self, Tone},
    mod_list,
    state::{MergedModItem, PendingDialog, WorkspaceView},
    theme,
    window::RainstallerWindow,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionDialogPolicyKind {
    DestructiveConfirm,
    FolderSwitchConfirm,
    RecoveryConfirm { primary_disabled: bool },
    InfoDismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionDialogInitialFocus {
    Primary,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionDialogEnterBehavior {
    Ignore,
    Dismiss,
    ConfirmPrimary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActionDialogFocusPolicy {
    initial_focus: ActionDialogInitialFocus,
    enter: ActionDialogEnterBehavior,
}

fn resolve_action_dialog_policy(kind: ActionDialogPolicyKind) -> ActionDialogFocusPolicy {
    match kind {
        ActionDialogPolicyKind::DestructiveConfirm
        | ActionDialogPolicyKind::FolderSwitchConfirm => ActionDialogFocusPolicy {
            initial_focus: ActionDialogInitialFocus::Dismiss,
            enter: ActionDialogEnterBehavior::Ignore,
        },
        ActionDialogPolicyKind::RecoveryConfirm { primary_disabled } => {
            if primary_disabled {
                ActionDialogFocusPolicy {
                    initial_focus: ActionDialogInitialFocus::Dismiss,
                    enter: ActionDialogEnterBehavior::Ignore,
                }
            } else {
                ActionDialogFocusPolicy {
                    initial_focus: ActionDialogInitialFocus::Primary,
                    enter: ActionDialogEnterBehavior::ConfirmPrimary,
                }
            }
        }
        ActionDialogPolicyKind::InfoDismiss => ActionDialogFocusPolicy {
            initial_focus: ActionDialogInitialFocus::Dismiss,
            enter: ActionDialogEnterBehavior::Dismiss,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConflictDialogRecovery {
    pub can_inspect_owner: bool,
    pub show_disable_cta: bool,
    pub disable_cta_disabled: bool,
}

pub(crate) fn conflict_dialog_recovery(
    game_state: Option<&GameState>,
    merged: &[MergedModItem],
    conflict_mod_id: &str,
    game_locked: bool,
) -> ConflictDialogRecovery {
    let can_inspect_owner = merged.iter().any(|m| m.id == conflict_mod_id);
    let show_disable_cta = game_state
        .and_then(|gs| gs.mods.get(conflict_mod_id))
        .is_some_and(|m| m.enabled);
    ConflictDialogRecovery {
        can_inspect_owner,
        show_disable_cta,
        disable_cta_disabled: game_locked,
    }
}

pub(crate) fn file_locked_target_folder_with(
    locked_path: &Path,
    verified_game_dir: Option<&Path>,
    dir_exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let fallback = verified_game_dir.filter(|p| !p.as_os_str().is_empty());
    let candidate = if locked_path.as_os_str().is_empty() {
        None
    } else if locked_path.is_absolute() {
        locked_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    } else {
        fallback
            .and_then(|g| g.join(locked_path).parent().map(Path::to_path_buf))
            .filter(|p| !p.as_os_str().is_empty())
    };
    if let Some(parent) = candidate
        && dir_exists(&parent)
    {
        return Some(parent);
    }
    fallback.filter(|g| dir_exists(g)).map(Path::to_path_buf)
}

pub(crate) fn can_install_missing_deps(
    has_catalog: bool,
    merged: &[MergedModItem],
    mod_id: &str,
    not_installed_deps: &[String],
) -> bool {
    if !has_catalog || not_installed_deps.is_empty() {
        return false;
    }
    let by_id: HashMap<&str, &MergedModItem> = merged.iter().map(|m| (m.id.as_str(), m)).collect();
    let Some(root) = by_id.get(mod_id).copied() else {
        return false;
    };
    // Guard against unlisted, blocked, or outdated root (avoids silent v1 -> catalog v2 upgrade
    // when `.rainstaller/disabled/` payload is incomplete in `stage_mod_for_enable`).
    let version_matches = root
        .installed_version
        .as_deref()
        .is_none_or(|v| v == root.version);
    if root.unlisted || mod_list::is_blocked(root) || root.has_update || !version_matches {
        return false;
    }

    // Walk catalog transitive `requires` closure from `root` to confirm every missing dep is
    // covered by `CoreEngine::install_mod` (rejects diverged local manifests).
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    visited.insert(root.id.as_str());
    for req in &root.requires {
        if visited.insert(req.as_str()) {
            queue.push_back(req.as_str());
        }
    }
    while let Some(dep_id) = queue.pop_front() {
        let Some(dep) = by_id.get(dep_id).copied() else {
            return false;
        };
        if dep.unlisted || (mod_list::is_blocked(dep) && !dep.enabled) {
            return false;
        }
        for next in &dep.requires {
            if visited.insert(next.as_str()) {
                queue.push_back(next.as_str());
            }
        }
    }

    not_installed_deps
        .iter()
        .all(|dep_id| visited.contains(dep_id.as_str()))
}

fn game_locked_tooltip(game_launching: bool, game_locked: bool) -> Option<&'static str> {
    if game_launching {
        Some("Wait for game launch to settle")
    } else if game_locked {
        Some("Wait for active mod operation to finish")
    } else {
        None
    }
}

fn jump_to_mod(
    entity: Entity<RainstallerWindow>,
    game_id: String,
    mod_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    entity.update(cx, |this, cx| {
        this.dismiss_pending_dialog(cx);
        let need_switch = {
            let app = this.app.read(cx);
            app.active_view != WorkspaceView::Game
                || app.selected_game_id.as_deref() != Some(game_id.as_str())
        };
        if need_switch {
            this.select_game(game_id, window, cx);
        }
        this.select_mod(mod_id, cx);
    });
}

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
        let initial_focus = window_entity.read(cx).action_dialog_initial_focus.clone();
        window_entity.update(cx, |this, _| {
            this.active_dialog_id = Some(id);
        });
        let win_entity = window_entity.clone();
        window.defer(cx, move |window, cx| {
            let still_open = {
                let win = win_entity.read(cx);
                win.active_dialog_id == Some(id) && win.app.read(cx).pending_dialog.is_some()
            };
            if still_open {
                initial_focus.focus(window, cx);
            }
        });
    } else if !has_pending && let Some(id) = active_id {
        window_entity.update(cx, |this, _| {
            this.active_dialog_id = None;
        });
        window.close_dialog_by_id(id, cx);
        let fallback = window_entity.read(cx).focus_handle.clone();
        controls::ensure_focus_after_dialog_close(&fallback, window, cx);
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

        let (active_id, live_pending, initial_focus) = {
            let win = render_entity.read(cx);
            (
                win.active_dialog_id,
                win.app.read(cx).pending_dialog.clone(),
                win.action_dialog_initial_focus.clone(),
            )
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

        let base =
            controls::dialog_surface(dialog, controls::DIALOG_WIDTH_CONFIRM, true, &p).on_close(
                move |_, _, cx| {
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
                },
            );

        let Some(pending) = pending else {
            return base;
        };

        let dismiss_entity = render_entity.clone();
        let dismiss_focus = initial_focus.clone();
        let dismiss_btn =
            move |id: &'static str, label: &'static str, tone: Tone, focus_on_open: bool| {
                let entity = dismiss_entity.clone();
                let focus_handle = dismiss_focus.clone();
                controls::button(id, label, None, tone, false, false, &p)
                    .min_w(px(controls::DIALOG_ACTION_MIN_W))
                    .when(focus_on_open, |b| b.track_focus(&focus_handle))
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.dismiss_pending_dialog(cx);
                        });
                    })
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

                let policy =
                    resolve_action_dialog_policy(ActionDialogPolicyKind::DestructiveConfirm);
                base.on_ok(move |_, _, _| policy.enter != ActionDialogEnterBehavior::Ignore)
                    .child(
                    controls::dialog_body()
                        .gap(px(10.0))
                        .child(controls::dialog_title(
                            format!("Disable {mod_name} and dependents?"),
                            &p,
                        ))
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
                    controls::dialog_footer(&p)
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
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .on_click(move |_, _, cx| {
                                let gid = confirm_gid.clone();
                                let mid = confirm_mid.clone();
                                confirm_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                    this.toggle_mod(gid, mid, false, true, cx);
                                });
                            }),
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-dep-disable",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        )),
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

                let policy =
                    resolve_action_dialog_policy(ActionDialogPolicyKind::DestructiveConfirm);
                base.on_ok(move |_, _, _| policy.enter != ActionDialogEnterBehavior::Ignore)
                    .child(
                    controls::dialog_body()
                        .gap(px(10.0))
                        .child(controls::dialog_title(
                            format!("Uninstall {mod_name} and dependents?"),
                            &p,
                        ))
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
                    controls::dialog_footer(&p)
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
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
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
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-dep-uninstall",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        )),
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
                let (has_catalog, merged, game_locked, game_launching) = {
                    let win = render_entity.read(cx);
                    let app = win.app.read(cx);
                    let ops = win.ops.read(cx);
                    (
                        app.catalog().is_some(),
                        app.merged_mods(&game_id),
                        ops.is_game_locked(&game_id),
                        ops.is_launching(&game_id),
                    )
                };
                let resolvable_ids: HashSet<&str> =
                    merged.iter().map(|m| m.id.as_str()).collect();
                let disabled_entries: Vec<(String, String, bool)> = disabled_deps
                    .iter()
                    .map(|dep_id| {
                        (
                            dep_id.clone(),
                            resolve_name(&game_id, dep_id),
                            resolvable_ids.contains(dep_id.as_str()),
                        )
                    })
                    .collect();
                let not_installed_entries: Vec<(String, String, bool)> = not_installed_deps
                    .iter()
                    .map(|dep_id| {
                        (
                            dep_id.clone(),
                            resolve_name(&game_id, dep_id),
                            resolvable_ids.contains(dep_id.as_str()),
                        )
                    })
                    .collect();
                let fallback_names: Vec<String> =
                    if disabled_entries.is_empty() && not_installed_entries.is_empty() {
                        missing_deps
                            .iter()
                            .map(|dep_id| resolve_name(&game_id, dep_id))
                            .collect()
                    } else {
                        Vec::new()
                    };
                let can_enable_all = not_installed_deps.is_empty();
                let can_install_missing = can_install_missing_deps(
                    has_catalog,
                    &merged,
                    &mod_id,
                    &not_installed_deps,
                );
                let any_missing_in_catalog =
                    not_installed_entries.iter().any(|(_, _, clickable)| *clickable);
                let locked_tip = game_locked_tooltip(game_launching, game_locked);
                let confirm_entity = render_entity.clone();
                let confirm_gid = game_id.clone();
                let confirm_mid = mod_id.clone();

                let policy = if can_enable_all || can_install_missing {
                    resolve_action_dialog_policy(ActionDialogPolicyKind::RecoveryConfirm {
                        primary_disabled: game_locked,
                    })
                } else {
                    resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss)
                };
                let ok_entity = render_entity.clone();
                let ok_gid = game_id.clone();
                let ok_mid = mod_id.clone();

                base.on_ok(move |_, _, cx| match policy.enter {
                    ActionDialogEnterBehavior::ConfirmPrimary => {
                        let gid = ok_gid.clone();
                        let mid = ok_mid.clone();
                        ok_entity.update(cx, |this, cx| {
                            if can_enable_all {
                                this.toggle_mod(gid, mid, true, true, cx);
                            } else {
                                this.install_mod(gid, mid, cx);
                            }
                        });
                        true
                    }
                    ActionDialogEnterBehavior::Dismiss => true,
                    ActionDialogEnterBehavior::Ignore => false,
                })
                .child(
                    controls::dialog_body()
                        .gap(px(12.0))
                        .child(controls::dialog_title("Enable required dependencies?", &p))
                        .child(div().text_size(px(13.0)).text_color(p.muted).child(
                            if message.trim().is_empty() {
                                format!("{mod_name} requires the following dependencies to be enabled first.")
                            } else {
                                message
                            },
                        ))
                        .when(!disabled_entries.is_empty(), |this| {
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
                                    .child(render_clickable_mod_list(
                                        "dlg-missing-disabled-list",
                                        &disabled_entries,
                                        &game_id,
                                        render_entity.clone(),
                                        p.layer,
                                        p.stroke,
                                        p.ink,
                                        &p,
                                    )),
                            )
                        })
                        .when(!not_installed_entries.is_empty(), |this| {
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
                                    .child(render_clickable_mod_list(
                                        "dlg-missing-uninstalled-list",
                                        &not_installed_entries,
                                        &game_id,
                                        render_entity.clone(),
                                        p.banner_warning_bg,
                                        p.banner_warning_border,
                                        p.banner_warning_fg,
                                        &p,
                                    )),
                            )
                        })
                        .when(
                            !can_enable_all && !can_install_missing && !any_missing_in_catalog,
                            |this| {
                                this.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.muted)
                                        .child(
                                            "Missing dependencies are not available in the current catalog.",
                                        ),
                                )
                            },
                        )
                        .when(!fallback_names.is_empty(), |this| {
                            this.child(render_name_list(
                                "dlg-missing-fallback-list",
                                &fallback_names,
                                &p,
                            ))
                        }),
                )
                .footer(if can_enable_all {
                    controls::dialog_footer(&p)
                        .child(
                            controls::button(
                                "dlg-enable-all-deps",
                                "Enable all",
                                None,
                                Tone::Accent,
                                false,
                                game_locked,
                                &p,
                            )
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .when(
                                policy.initial_focus == ActionDialogInitialFocus::Primary,
                                |b| b.track_focus(&initial_focus),
                            )
                            .when_some(locked_tip, |b, tip| {
                                b.tooltip(move |window, cx| controls::tooltip(tip, window, cx))
                            })
                            .on_click(move |_, _, cx| {
                                let gid = confirm_gid.clone();
                                let mid = confirm_mid.clone();
                                confirm_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                    this.toggle_mod(gid, mid, true, true, cx);
                                });
                            }),
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-missing-deps",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        ))
                } else if can_install_missing {
                    controls::dialog_footer(&p)
                        .child(
                            controls::button(
                                "dlg-install-and-enable-deps",
                                "Install & enable",
                                Some(IconName::Download),
                                Tone::Accent,
                                false,
                                game_locked,
                                &p,
                            )
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .when(
                                policy.initial_focus == ActionDialogInitialFocus::Primary,
                                |b| b.track_focus(&initial_focus),
                            )
                            .when_some(locked_tip, |b, tip| {
                                b.tooltip(move |window, cx| controls::tooltip(tip, window, cx))
                            })
                            .on_click(move |_, _, cx| {
                                let gid = confirm_gid.clone();
                                let mid = confirm_mid.clone();
                                confirm_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                    this.install_mod(gid, mid, cx);
                                });
                            }),
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-missing-deps",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        ))
                } else {
                    controls::dialog_footer(&p).child(dismiss_btn(
                        "dlg-close-missing-deps",
                        "Close",
                        Tone::Accent,
                        policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                    ))
                })
            }
            PendingDialog::Conflict {
                game_id,
                mod_id,
                conflict_mod_id,
                path,
                message,
            } => {
                let (owner_name, target_name, recovery, game_launching) = {
                    let win = render_entity.read(cx);
                    let app = win.app.read(cx);
                    let ops = win.ops.read(cx);
                    let merged = app.merged_mods(&game_id);
                    let gs = app.game_state(&game_id);
                    let game_locked = ops.is_game_locked(&game_id);
                    let game_launching = ops.is_launching(&game_id);
                    let recovery =
                        conflict_dialog_recovery(gs, &merged, &conflict_mod_id, game_locked);
                    (
                        app.mod_display_name(&game_id, &conflict_mod_id),
                        app.mod_display_name(&game_id, &mod_id),
                        recovery,
                        game_launching,
                    )
                };
                let locked_tip =
                    game_locked_tooltip(game_launching, recovery.disable_cta_disabled);
                let inspect_entity = render_entity.clone();
                let inspect_gid = game_id.clone();
                let inspect_mid = conflict_mod_id.clone();
                let inspect_tip = format!("Inspect {owner_name}");
                let disable_entity = render_entity.clone();
                let disable_gid = game_id.clone();
                let disable_mid = conflict_mod_id.clone();
                let hover = p.hover;
                let press = p.press;
                let accent = p.accent;
                let policy = if recovery.show_disable_cta {
                    resolve_action_dialog_policy(ActionDialogPolicyKind::RecoveryConfirm {
                        primary_disabled: recovery.disable_cta_disabled,
                    })
                } else {
                    resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss)
                };
                let ok_entity = render_entity.clone();
                let ok_gid = game_id.clone();
                let ok_mid = conflict_mod_id.clone();

                let owner_content = h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .text_color(p.muted)
                            .child("Owned by:"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.ink)
                            .child(owner_name.clone()),
                    );

                let owner_row = if recovery.can_inspect_owner {
                    BaseButton::new("dlg-conflict-owner-row")
                        .w_full()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap(px(8.0))
                        .line_height(relative(4.0 / 3.0))
                        .rounded(theme::RADIUS_CONTROL)
                        .px(px(6.0))
                        .py(px(4.0))
                        .mx(px(-6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .focus_visible(move |s| s.shadow(controls::focus_ring(accent)))
                        .accessibility_label(inspect_tip.clone())
                        .tooltip(move |window, cx| {
                            controls::tooltip(inspect_tip.clone(), window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            jump_to_mod(
                                inspect_entity.clone(),
                                inspect_gid.clone(),
                                inspect_mid.clone(),
                                window,
                                cx,
                            );
                        })
                        .child(owner_content)
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(p.faint),
                        )
                        .into_any_element()
                } else {
                    h_flex()
                        .id("dlg-conflict-owner-row")
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(theme::RADIUS_CONTROL)
                        .px(px(6.0))
                        .py(px(4.0))
                        .mx(px(-6.0))
                        .child(owner_content)
                        .into_any_element()
                };

                base.on_ok(move |_, _, cx| match policy.enter {
                    ActionDialogEnterBehavior::ConfirmPrimary => {
                        let gid = ok_gid.clone();
                        let mid = ok_mid.clone();
                        ok_entity.update(cx, |this, cx| {
                            this.toggle_mod(gid, mid, false, false, cx);
                        });
                        true
                    }
                    ActionDialogEnterBehavior::Dismiss => true,
                    ActionDialogEnterBehavior::Ignore => false,
                })
                .child(
                    controls::dialog_body()
                        .gap(px(10.0))
                        .child(controls::dialog_title("File conflict detected", &p))
                        .child(div().text_size(px(13.0)).text_color(p.muted).child(
                            if message.trim().is_empty() {
                                format!("{target_name} conflicts with {owner_name}.")
                            } else {
                                message
                            },
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap(px(4.0))
                                .p(px(10.0))
                                .rounded(theme::RADIUS_CARD)
                                .bg(p.layer)
                                .border_1()
                                .border_color(p.stroke)
                                .child(owner_row)
                                .child(
                                    div()
                                        .min_w_0()
                                        .font_family(mono_family.clone())
                                        .text_size(px(12.0))
                                        .text_color(p.ink)
                                        .child(path),
                                ),
                        ),
                )
                .footer(if recovery.show_disable_cta {
                    controls::dialog_footer(&p)
                        .child(
                            controls::button(
                                "dlg-disable-conflicting",
                                "Disable conflicting",
                                None,
                                Tone::Accent,
                                false,
                                recovery.disable_cta_disabled,
                                &p,
                            )
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .when(
                                policy.initial_focus == ActionDialogInitialFocus::Primary,
                                |b| b.track_focus(&initial_focus),
                            )
                            .when_some(locked_tip, |b, tip| {
                                b.tooltip(move |window, cx| controls::tooltip(tip, window, cx))
                            })
                            .on_click(move |_, _, cx| {
                                let gid = disable_gid.clone();
                                let mid = disable_mid.clone();
                                disable_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                    this.toggle_mod(gid, mid, false, false, cx);
                                });
                            }),
                        )
                        .child(dismiss_btn(
                            "dlg-close-conflict",
                            "Close",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        ))
                } else {
                    controls::dialog_footer(&p).child(dismiss_btn(
                        "dlg-close-conflict",
                        "Close",
                        Tone::Accent,
                        policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                    ))
                })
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

                let policy =
                    resolve_action_dialog_policy(ActionDialogPolicyKind::DestructiveConfirm);
                base.on_ok(move |_, _, _| policy.enter != ActionDialogEnterBehavior::Ignore)
                    .child(
                    controls::dialog_body()
                        .gap(px(12.0))
                        .child(controls::dialog_title(format!("Uninstall {mod_name}?"), &p))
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
                    controls::dialog_footer(&p)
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
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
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
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-uninstall",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        )),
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

                let policy =
                    resolve_action_dialog_policy(ActionDialogPolicyKind::FolderSwitchConfirm);
                base.on_ok(move |_, _, _| policy.enter != ActionDialogEnterBehavior::Ignore)
                    .child(
                    controls::dialog_body()
                        .gap(px(10.0))
                        .child(controls::dialog_title("Enabled mods in current folder", &p))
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
                                .min_w_0()
                                .gap(px(8.0))
                                .p(px(10.0))
                                .rounded(theme::RADIUS_CARD)
                                .bg(p.layer)
                                .border_1()
                                .border_color(p.stroke)
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.muted)
                                                .child("Current folder"),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .font_family(mono_family.clone())
                                                .text_size(px(12.0))
                                                .text_color(p.ink)
                                                .child(current_text),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(p.muted)
                                                .child("Target folder"),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .font_family(mono_family.clone())
                                                .text_size(px(12.0))
                                                .text_color(p.ink)
                                                .child(target_text),
                                        ),
                                ),
                        ),
                )
                .footer(
                    controls::dialog_footer(&p)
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
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .on_click(move |_, _, cx| {
                                let gid = confirm_gid.clone();
                                let target = confirm_target.clone();
                                confirm_entity.update(cx, |this, cx| {
                                    this.dismiss_pending_dialog(cx);
                                    this.confirm_folder_switch(gid, target, cx);
                                });
                            }),
                        )
                        .child(dismiss_btn(
                            "dlg-cancel-folder-switch",
                            "Cancel",
                            Tone::Plain,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        )),
                )
            }
            PendingDialog::UnmanagedNotice { title, notices } => {
                let policy = resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss);
                base.on_ok(move |_, _, _| policy.enter == ActionDialogEnterBehavior::Dismiss)
                    .child(
                        controls::dialog_body()
                            .gap(px(10.0))
                            .child(controls::dialog_title(title, &p))
                            .child(render_name_list("dlg-unmanaged-list", &notices, &p)),
                    )
                    .footer(controls::dialog_footer(&p).child(dismiss_btn(
                        "dlg-unmanaged-ok",
                        "OK",
                        Tone::Accent,
                        policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                    )))
            }
            PendingDialog::FileLocked {
                game_id,
                path,
                message,
            } => {
                let verified_game_dir = {
                    let app = render_entity.read(cx).app.read(cx);
                    let folder = app.folder_info(&game_id);
                    folder
                        .is_verified()
                        .then(|| folder.active_path().map(Path::to_path_buf))
                        .flatten()
                };
                let target_folder = file_locked_target_folder_with(
                    &path,
                    verified_game_dir.as_deref(),
                    |p| p.is_dir(),
                );
                let open_entity = render_entity.clone();

                let policy = resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss);
                base.on_ok(move |_, _, _| policy.enter == ActionDialogEnterBehavior::Dismiss)
                    .child(
                    controls::dialog_body()
                        .gap(px(10.0))
                        .child(controls::dialog_title("File is in use", &p))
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
                                .min_w_0()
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
                .footer(
                    controls::dialog_footer(&p)
                        .when_some(target_folder, |this, dir| {
                            this.child(
                                controls::button(
                                    "dlg-open-locked-folder",
                                    "Open folder",
                                    Some(IconName::FolderOpen),
                                    Tone::Plain,
                                    false,
                                    false,
                                    &p,
                                )
                                .min_w(px(controls::DIALOG_ACTION_MIN_W))
                                .on_click(move |_, _, cx| {
                                    let dir = dir.clone();
                                    open_entity.update(cx, |this, cx| {
                                        this.open_folder(dir, cx);
                                    });
                                }),
                            )
                        })
                        .child(dismiss_btn(
                            "dlg-close-file-locked",
                            "Close",
                            Tone::Accent,
                            policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                        )),
                )
            }
            PendingDialog::GameRunning {
                game_id,
                game_name,
                executable,
                pid,
            } => {
                let policy = resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss);
                base.on_ok(move |_, _, _| policy.enter == ActionDialogEnterBehavior::Dismiss)
                    .child(
                        controls::dialog_body()
                            .id(SharedString::from(format!("dlg-game-running-{game_id}")))
                            .gap(px(10.0))
                            .child(controls::dialog_title(
                                format!("{game_name} is running"),
                                &p,
                            ))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.muted)
                                    .child("Close the game before changing mods, then try again."),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .min_w_0()
                                    .p(px(10.0))
                                    .rounded(theme::RADIUS_CARD)
                                    .bg(p.layer)
                                    .border_1()
                                    .border_color(p.stroke)
                                    .font_family(mono_family.clone())
                                    .text_size(px(12.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(p.ink)
                                            .child(SharedString::from(executable)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(p.muted)
                                            .font_features(theme::tabular())
                                            .child(SharedString::from(format!("PID {pid}"))),
                                    ),
                            ),
                    )
                    .footer(controls::dialog_footer(&p).child(dismiss_btn(
                        "dlg-close-game-running",
                        "OK",
                        Tone::Accent,
                        policy.initial_focus == ActionDialogInitialFocus::Dismiss,
                    )))
            }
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

#[allow(clippy::too_many_arguments)]
fn render_clickable_mod_list(
    id: &'static str,
    entries: &[(String, String, bool)],
    game_id: &str,
    entity: Entity<RainstallerWindow>,
    bg: Hsla,
    border_color: Hsla,
    fg: Hsla,
    p: &theme::ShellPalette,
) -> impl IntoElement {
    let hover = p.hover;
    let press = p.press;
    let faint = p.faint;
    let accent = p.accent;
    let gid_base = game_id.to_string();

    v_flex()
        .id(id)
        .max_h(px(200.0))
        .overflow_y_scrollbar()
        .gap(px(2.0))
        .p(px(6.0))
        .rounded(theme::RADIUS_CARD)
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .children(entries.iter().map(move |(mod_id, name, clickable)| {
            let row_id = SharedString::from(format!("{id}-row-{mod_id}"));
            let label = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(fg)
                .child(name.clone());
            if *clickable {
                let jump_entity = entity.clone();
                let jump_gid = gid_base.clone();
                let jump_mid = mod_id.clone();
                let tip = format!("Inspect {name}");
                BaseButton::new(row_id)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .gap(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .line_height(relative(4.0 / 3.0))
                    .rounded(theme::RADIUS_CONTROL)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(press))
                    .focus_visible(move |s| s.shadow(controls::focus_ring(accent)))
                    .accessibility_label(tip.clone())
                    .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                    .on_click(move |_, window, cx| {
                        jump_to_mod(
                            jump_entity.clone(),
                            jump_gid.clone(),
                            jump_mid.clone(),
                            window,
                            cx,
                        );
                    })
                    .child(label)
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(12.0))
                            .flex_shrink_0()
                            .text_color(faint),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .id(row_id)
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .rounded(theme::RADIUS_CONTROL)
                    .child(label)
                    .into_any_element()
            }
        }))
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rainstaller_core::{GameState, InstalledMod, ModStatus};

    use super::*;
    use crate::state::MergedModItem;

    fn sample_mod(id: &str) -> MergedModItem {
        MergedModItem {
            id: id.into(),
            game_id: "gtfo".into(),
            name: id.into(),
            summary: String::new(),
            description: None,
            author: None,
            version: "1.0.0".into(),
            installed_version: None,
            role: None,
            tags: Vec::new(),
            requires: Vec::new(),
            min_app_version: None,
            requires_app_update: false,
            recommends: Vec::new(),
            active_conflicts: Vec::new(),
            download_size: None,
            installed: None,
            enabled: false,
            status: ModStatus::Ok,
            has_update: false,
            unlisted: false,
            unsupported_strategy: false,
        }
    }

    fn installed_record(id: &str, enabled: bool) -> InstalledMod {
        InstalledMod {
            id: id.into(),
            game_id: "gtfo".into(),
            name: id.into(),
            version: "1.0.0".into(),
            role: String::new(),
            enabled,
            status: ModStatus::Ok,
            requires: Vec::new(),
            conflicts: Vec::new(),
            installed_at: String::new(),
            updated_at: String::new(),
            files: Vec::new(),
        }
    }

    #[test]
    fn file_locked_target_folder_resolves_absolute_relative_and_fallback_dirs() {
        let game_dir = PathBuf::from(r"C:\Games\GTFO");
        let plugins_dir = PathBuf::from(r"C:\Games\GTFO\BepInEx\plugins");

        // Absolute file path whose parent exists.
        assert_eq!(
            file_locked_target_folder_with(
                Path::new(r"C:\Games\GTFO\BepInEx\plugins\Foo.dll"),
                Some(&game_dir),
                |p| p == plugins_dir || p == game_dir,
            ),
            Some(plugins_dir.clone())
        );

        // Relative file path resolved against verified game_dir.
        assert_eq!(
            file_locked_target_folder_with(
                Path::new(r"BepInEx\plugins\Foo.dll"),
                Some(&game_dir),
                |p| p == plugins_dir || p == game_dir,
            ),
            Some(plugins_dir)
        );

        // Missing parent falls back to verified game_dir.
        assert_eq!(
            file_locked_target_folder_with(
                Path::new(r"C:\Games\GTFO\Missing\Foo.dll"),
                Some(&game_dir),
                |p| p == game_dir,
            ),
            Some(game_dir.clone())
        );

        // Blank path falls back to verified game_dir; returns None when nothing exists.
        assert_eq!(
            file_locked_target_folder_with(Path::new(""), Some(&game_dir), |p| p == game_dir),
            Some(game_dir)
        );
        assert_eq!(
            file_locked_target_folder_with(Path::new(r"BepInEx\Foo.dll"), None, |_| true),
            None
        );
        assert_eq!(
            file_locked_target_folder_with(
                Path::new(r"C:\Missing\Foo.dll"),
                Some(Path::new(r"C:\MissingGame")),
                |_| false,
            ),
            None
        );
    }

    #[test]
    fn conflict_dialog_recovery_gates_managed_enabled_vs_disabled_unmanaged_and_locked() {
        let mut gs = GameState::default();
        gs.mods
            .insert("owner".into(), installed_record("owner", true));
        gs.mods.insert(
            "disabled-mod".into(),
            installed_record("disabled-mod", false),
        );
        let merged = vec![sample_mod("owner"), sample_mod("disabled-mod")];

        assert_eq!(
            conflict_dialog_recovery(Some(&gs), &merged, "owner", false),
            ConflictDialogRecovery {
                can_inspect_owner: true,
                show_disable_cta: true,
                disable_cta_disabled: false,
            }
        );
        assert_eq!(
            conflict_dialog_recovery(Some(&gs), &merged, "owner", true),
            ConflictDialogRecovery {
                can_inspect_owner: true,
                show_disable_cta: true,
                disable_cta_disabled: true,
            }
        );
        assert_eq!(
            conflict_dialog_recovery(Some(&gs), &merged, "disabled-mod", false),
            ConflictDialogRecovery {
                can_inspect_owner: true,
                show_disable_cta: false,
                disable_cta_disabled: false,
            }
        );
        assert_eq!(
            conflict_dialog_recovery(Some(&gs), &merged, "unmanaged-file", false),
            ConflictDialogRecovery {
                can_inspect_owner: false,
                show_disable_cta: false,
                disable_cta_disabled: false,
            }
        );
    }

    #[test]
    fn can_install_missing_deps_checks_catalog_blocking_outdated_and_diverged_manifests() {
        let mut root = sample_mod("root");
        root.installed = Some(installed_record("root", false));
        root.installed_version = Some("1.0.0".into());
        root.requires = vec!["dep-a".into()];

        let mut dep_a = sample_mod("dep-a");
        dep_a.requires = vec!["dep-b".into()];
        let dep_b = sample_mod("dep-b");
        let dep_legacy = sample_mod("dep-legacy");

        let merged = vec![root.clone(), dep_a.clone(), dep_b.clone(), dep_legacy];

        // Direct + transitive catalog deps covered and unblocked -> eligible.
        assert!(can_install_missing_deps(
            true,
            &merged,
            "root",
            &["dep-a".into(), "dep-b".into()],
        ));

        // No catalog or empty missing list -> not eligible.
        assert!(!can_install_missing_deps(
            false,
            &merged,
            "root",
            &["dep-a".into()],
        ));
        assert!(!can_install_missing_deps(true, &merged, "root", &[]));

        // Diverged local manifest: dep-legacy exists in catalog but is NOT in root's catalog requires.
        assert!(!can_install_missing_deps(
            true,
            &merged,
            "root",
            &["dep-legacy".into()],
        ));

        // Outdated installed root (v1 installed vs v2 catalog) -> reject to prevent silent upgrade.
        let mut outdated_root = root.clone();
        outdated_root.version = "2.0.0".into();
        outdated_root.has_update = true;
        assert!(!can_install_missing_deps(
            true,
            &[outdated_root, dep_a.clone(), dep_b.clone()],
            "root",
            &["dep-a".into()],
        ));

        // Unlisted root -> not eligible.
        let mut unlisted_root = root.clone();
        unlisted_root.unlisted = true;
        assert!(!can_install_missing_deps(
            true,
            &[unlisted_root, dep_a.clone(), dep_b.clone()],
            "root",
            &["dep-a".into()],
        ));

        // Blocked transitive dep -> not eligible.
        let mut blocked_dep = dep_b;
        blocked_dep.requires_app_update = true;
        assert!(!can_install_missing_deps(
            true,
            &[root, dep_a, blocked_dep],
            "root",
            &["dep-a".into(), "dep-b".into()],
        ));
    }

    #[test]
    fn action_dialog_policy_protects_destructive_and_folder_switch_from_accidental_enter() {
        assert_eq!(
            resolve_action_dialog_policy(ActionDialogPolicyKind::DestructiveConfirm),
            ActionDialogFocusPolicy {
                initial_focus: ActionDialogInitialFocus::Dismiss,
                enter: ActionDialogEnterBehavior::Ignore,
            }
        );
        assert_eq!(
            resolve_action_dialog_policy(ActionDialogPolicyKind::FolderSwitchConfirm),
            ActionDialogFocusPolicy {
                initial_focus: ActionDialogInitialFocus::Dismiss,
                enter: ActionDialogEnterBehavior::Ignore,
            }
        );
        assert_eq!(
            resolve_action_dialog_policy(ActionDialogPolicyKind::RecoveryConfirm {
                primary_disabled: false,
            }),
            ActionDialogFocusPolicy {
                initial_focus: ActionDialogInitialFocus::Primary,
                enter: ActionDialogEnterBehavior::ConfirmPrimary,
            }
        );
        assert_eq!(
            resolve_action_dialog_policy(ActionDialogPolicyKind::RecoveryConfirm {
                primary_disabled: true,
            }),
            ActionDialogFocusPolicy {
                initial_focus: ActionDialogInitialFocus::Dismiss,
                enter: ActionDialogEnterBehavior::Ignore,
            }
        );
        assert_eq!(
            resolve_action_dialog_policy(ActionDialogPolicyKind::InfoDismiss),
            ActionDialogFocusPolicy {
                initial_focus: ActionDialogInitialFocus::Dismiss,
                enter: ActionDialogEnterBehavior::Dismiss,
            }
        );
    }
}
