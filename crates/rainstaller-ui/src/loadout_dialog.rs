use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    App, Entity, Focusable as _, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::Disableable as _,
    component::{
        ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _,
        checkbox::Checkbox,
        dialog::{Dialog, DialogId},
        h_flex,
        input::Input,
        progress::Progress,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{
    AppError, LoadoutApplyResult, LoadoutDisableReason, LoadoutPlan, State, plan_loadout,
};

use crate::{
    controls::{self, Tone},
    state::{
        AppModel, ImportLoadoutState, LoadoutApplyFeedback, WorkspaceView, normalize_version_tag,
    },
    theme::{self, ShellPalette},
    window::RainstallerWindow,
};

const EMPTY_CODE_HINT: &str =
    "Paste a RAIN1-… code shared by a teammate to preview changes before applying.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyCtaState {
    pub label: String,
    pub disabled: bool,
}

/// Map `decode_loadout` errors into actionable copy naming the problem and recovery.
pub fn friendly_decode_error(err: &AppError) -> String {
    match err {
        AppError::InvalidInput(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("must start with") {
                "Invalid code prefix. Copy the full share code starting with RAIN1- and try again."
                    .to_string()
            } else if lower.contains("checksum mismatch") {
                "Share code checksum failed — it looks corrupted or cut off. Ask for a fresh copy and try again."
                    .to_string()
            } else if lower.contains("exceeds maximum length") {
                "Share code is too large to import (exceeds the 128 KiB character limit). Ask the sender to export a smaller loadout."
                    .to_string()
            } else if lower.contains("exceeds") {
                "Share code is too large to import (exceeds the 64 KiB limit). Ask the sender to export a smaller loadout."
                    .to_string()
            } else if lower.contains("trailing bytes") {
                "Share code contains unexpected extra data. Copy only the complete RAIN1-… code and try again."
                    .to_string()
            } else if lower.contains("contains no mods") {
                "Share code contains no mods. Enable at least one catalog mod before exporting a loadout."
                    .to_string()
            } else if lower.contains("invalid base64") {
                "Share code contains invalid characters. Copy the complete RAIN1-… code without omissions and try again."
                    .to_string()
            } else if lower.contains("truncated") {
                "Share code is incomplete. Copy the full RAIN1-… code and try again.".to_string()
            } else if lower.contains("deflate") {
                "Share code could not be decompressed. Copy the full RAIN1-… code again."
                    .to_string()
            } else if lower.contains("utf-8") {
                "Share code data is unreadable. Ask the sender for a fresh RAIN1-… code and try again."
                    .to_string()
            } else if lower.contains("empty mod entry") {
                "Share code contains an invalid empty mod entry. Ask the sender to export the loadout again."
                    .to_string()
            } else if lower.contains("payload is empty") {
                "Share code is empty. Copy a valid RAIN1-… loadout code and try again.".to_string()
            } else {
                format!(
                    "Could not read share code: {msg}. Copy a valid RAIN1-… code and try again."
                )
            }
        }
        AppError::Validation { message, .. } => format!(
            "Share code contains an invalid entry ({message}). Ask the sender to export a fresh code."
        ),
        other => {
            format!("Could not read share code: {other}. Copy a valid RAIN1-… code and try again.")
        }
    }
}

/// Optional muted reason string shown beneath a row in the Disable diff section.
pub fn format_disable_reason(
    reason: &LoadoutDisableReason,
    resolve_name: impl Fn(&str) -> String,
) -> Option<String> {
    match reason {
        LoadoutDisableReason::ExtraMod => None,
        LoadoutDisableReason::ConflictsWith { target_ids } => {
            let names = join_resolved_names(target_ids, resolve_name);
            Some(format!("Conflicts with {names}"))
        }
        LoadoutDisableReason::DependsOnConflicting {
            conflicting_mod_ids,
        } => {
            let names = join_resolved_names(conflicting_mod_ids, resolve_name);
            Some(format!("Depends on conflicting {names}"))
        }
    }
}

fn join_resolved_names(ids: &[String], resolve_name: impl Fn(&str) -> String) -> String {
    if ids.is_empty() {
        return "another mod".to_string();
    }
    ids.iter()
        .map(|id| resolve_name(id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Resolve the Import Loadout primary CTA label and disabled state.
pub fn resolve_apply_cta(
    has_decoded: bool,
    plan: Option<&LoadoutPlan>,
    folder_verified: bool,
    game_busy: bool,
) -> ApplyCtaState {
    if !has_decoded {
        return ApplyCtaState {
            label: "Apply Loadout".to_string(),
            disabled: true,
        };
    }
    let Some(plan) = plan else {
        return ApplyCtaState {
            label: "Apply Loadout".to_string(),
            disabled: true,
        };
    };
    let blocked = !plan.game_in_catalog
        || plan.target_mod_ids.is_empty()
        || !plan.internal_conflicts.is_empty()
        || !plan.unsupported_targets.is_empty()
        || !folder_verified
        || game_busy;
    if blocked {
        return ApplyCtaState {
            label: "Apply Loadout".to_string(),
            disabled: true,
        };
    }
    match plan.change_count() {
        0 => ApplyCtaState {
            label: "Already matches this loadout".to_string(),
            disabled: true,
        },
        1 => ApplyCtaState {
            label: "Apply Loadout (1 change)".to_string(),
            disabled: false,
        },
        n => ApplyCtaState {
            label: format!("Apply Loadout ({n} changes)"),
            disabled: false,
        },
    }
}

/// Format the completion toast after applying a loadout.
pub fn format_apply_loadout_toast(game_name: &str, res: &LoadoutApplyResult) -> String {
    let mut parts = Vec::new();
    if !res.installed.is_empty() {
        parts.push(format!("{} installed", res.installed.len()));
    }
    if !res.updated.is_empty() {
        parts.push(format!("{} updated", res.updated.len()));
    }
    if !res.enabled.is_empty() {
        parts.push(format!("{} enabled", res.enabled.len()));
    }
    if !res.disabled.is_empty() {
        parts.push(format!("{} disabled", res.disabled.len()));
    }
    if parts.is_empty() {
        format!("{game_name} already matches this loadout")
    } else {
        format!("Applied {game_name} loadout: {}", parts.join(", "))
    }
}

/// Whether pressing Enter in the Import Loadout dialog should submit the plan.
fn should_apply_loadout_on_enter(applying: bool, cta_disabled: bool) -> bool {
    !applying && !cta_disabled
}

/// Build a minimal in-memory `State` for live `plan_loadout` recomputation without touching disk.
pub fn build_state_for_plan(app: &AppModel, game_id: &str) -> State {
    let mut state = State::default();
    if let Some(gs) = app.game_states.get(game_id) {
        state.games.insert(game_id.to_string(), gs.clone());
    }
    state
}

/// Synchronize the window's overlay Import Loadout dialog with `AppModel::import_loadout_dialog`.
pub fn sync_import_loadout_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let (has_dialog, active_id, input) = {
        let win = window_entity.read(cx);
        (
            win.app.read(cx).import_loadout_dialog.is_some(),
            win.import_loadout_dialog_id,
            win.loadout_code_input.clone(),
        )
    };

    if has_dialog && active_id.is_none() {
        let id = open_import_loadout_dialog(window_entity.clone(), window, cx);
        window_entity.update(cx, |this, _| {
            this.import_loadout_dialog_id = Some(id);
        });
        let win_entity = window_entity.clone();
        window.defer(cx, move |window, cx| {
            let still_open = {
                let win = win_entity.read(cx);
                win.import_loadout_dialog_id == Some(id)
                    && win.app.read(cx).import_loadout_dialog.is_some()
            };
            if still_open {
                input.focus_handle(cx).focus(window, cx);
            }
        });
    } else if !has_dialog && let Some(id) = active_id {
        window_entity.update(cx, |this, _| {
            this.import_loadout_dialog_id = None;
        });
        window.close_dialog_by_id(id, cx);
        let fallback = window_entity.read(cx).focus_handle.clone();
        controls::ensure_focus_after_dialog_close(&fallback, window, cx);
    }
}

/// Open the Import Loadout overlay dialog via `WindowExt::open_dialog`.
///
/// Never calls `cx.new(...)` inside the builder closure; owns `loadout_code_input` on
/// `RainstallerWindow` and guards `on_close` and live reads with `Rc<Cell<Option<DialogId>>>`.
pub fn open_import_loadout_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let opened_id_slot: Rc<Cell<Option<DialogId>>> = Rc::new(Cell::new(None));
    let on_close_slot = Rc::clone(&opened_id_slot);
    let render_id_slot = Rc::clone(&opened_id_slot);
    let snapshot: Rc<RefCell<Option<ImportLoadoutState>>> = Rc::new(RefCell::new(
        window_entity
            .read(cx)
            .app
            .read(cx)
            .import_loadout_dialog
            .clone(),
    ));
    let snapshot_for_render = Rc::clone(&snapshot);
    let preview_snapshot: Rc<RefCell<Option<PreviewData>>> = Rc::new(RefCell::new(None));
    let preview_snapshot_for_render = Rc::clone(&preview_snapshot);
    let close_entity = window_entity.clone();
    let render_entity = window_entity;

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        let p = theme::shell_palette(cx);
        let mono_family = cx.theme().mono_font_family.clone();

        let (active_id, live_state, loadout_code_input) = {
            let win = render_entity.read(cx);
            (
                win.import_loadout_dialog_id,
                win.app.read(cx).import_loadout_dialog.clone(),
                win.loadout_code_input.clone(),
            )
        };
        let expected_id = render_id_slot.get();
        let dlg_state = if expected_id.is_some()
            && active_id == expected_id
            && let Some(live) = live_state
        {
            *snapshot_for_render.borrow_mut() = Some(live.clone());
            Some(live)
        } else {
            snapshot_for_render.borrow().clone()
        };

        let applying = dlg_state.as_ref().is_some_and(|s| s.applying);
        let on_close_entity = close_entity.clone();
        let on_close_id = Rc::clone(&on_close_slot);

        let base = controls::dialog_surface(dialog, controls::DIALOG_WIDTH_WIDE, !applying, &p)
            .on_close(move |_, _, cx| {
                let expected_id = on_close_id.get();
                on_close_entity.update(cx, |this, cx| {
                    if expected_id.is_some() && this.import_loadout_dialog_id != expected_id {
                        return;
                    }
                    if this.loadout_apply_cancel_active()
                        || this
                            .app
                            .read(cx)
                            .import_loadout_dialog
                            .as_ref()
                            .is_some_and(|d| d.applying)
                    {
                        return;
                    }
                    this.import_loadout_dialog_id = None;
                    this.app.update(cx, |app, cx| {
                        if app.import_loadout_dialog.take().is_some() {
                            cx.notify();
                        }
                    });
                });
            });

        let Some(dlg_state) = dlg_state else {
            return base;
        };

        render_import_loadout_dialog(
            base,
            dlg_state,
            loadout_code_input,
            render_entity.clone(),
            &preview_snapshot_for_render,
            mono_family,
            &p,
            window,
            cx,
        )
    });

    opened_id_slot.set(Some(id));
    id
}

fn resolve_preview_snapshot<T: Clone>(
    applying: bool,
    has_decoded: bool,
    cached: &mut Option<T>,
    compute: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if !has_decoded {
        *cached = None;
        return None;
    }
    if applying && let Some(frozen) = cached.clone() {
        return Some(frozen);
    }
    let fresh = compute();
    *cached = fresh.clone();
    fresh
}

#[allow(clippy::too_many_arguments)]
fn render_import_loadout_dialog(
    dialog: Dialog,
    dlg_state: ImportLoadoutState,
    loadout_code_input: Entity<gpui_kit::component::input::InputState>,
    window_entity: Entity<RainstallerWindow>,
    preview_snapshot: &Rc<RefCell<Option<PreviewData>>>,
    mono_family: SharedString,
    p: &ShellPalette,
    window: &mut Window,
    cx: &mut App,
) -> Dialog {
    let p = *p;
    let applying = dlg_state.applying;

    let preview = resolve_preview_snapshot(
        applying,
        dlg_state.decoded.is_some(),
        &mut preview_snapshot.borrow_mut(),
        || {
            dlg_state.decoded.as_ref().map(|decoded| {
                let win = window_entity.read(cx);
                let app = win.app.read(cx);
                let ops = win.ops.read(cx);
                let plan_state = build_state_for_plan(app, &decoded.game_id);
                let plan = app
                    .catalog
                    .as_ref()
                    .map(|cat| plan_loadout(decoded, cat, &plan_state, dlg_state.keep_extra_mods));
                let game_name = app
                    .catalog
                    .as_ref()
                    .and_then(|cat| cat.games.iter().find(|g| g.id == decoded.game_id))
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| decoded.game_id.clone());
                let switches_from = (app.active_view == WorkspaceView::Game)
                    .then(|| app.active_game())
                    .flatten()
                    .filter(|g| g.id != decoded.game_id)
                    .map(|g| g.name.clone());
                let folder_verified = app.folder_info(&decoded.game_id).is_verified();
                let game_busy =
                    ops.has_active_game_op(&decoded.game_id) || ops.is_launching(&decoded.game_id);
                let resolve_name = |mod_id: &str| app.mod_display_name(&decoded.game_id, mod_id);

                let install_rows: Vec<String> = plan
                    .as_ref()
                    .map(|pl| {
                        pl.install_and_enable
                            .iter()
                            .map(|id| resolve_name(id))
                            .collect()
                    })
                    .unwrap_or_default();
                let update_rows: Vec<(String, String)> = plan
                    .as_ref()
                    .map(|pl| {
                        pl.update_and_enable
                            .iter()
                            .map(|item| {
                                let arrow = format!(
                                    "v{} → v{}",
                                    normalize_version_tag(&item.from_version),
                                    normalize_version_tag(&item.to_version)
                                );
                                (resolve_name(&item.mod_id), arrow)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let enable_rows: Vec<String> = plan
                    .as_ref()
                    .map(|pl| pl.enable.iter().map(|id| resolve_name(id)).collect())
                    .unwrap_or_default();
                let disable_rows: Vec<(String, Option<String>)> = plan
                    .as_ref()
                    .map(|pl| {
                        pl.disable
                            .iter()
                            .map(|item| {
                                let reason = format_disable_reason(&item.reason, resolve_name);
                                (resolve_name(&item.mod_id), reason)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let conflict_lines: Vec<String> = plan
                    .as_ref()
                    .map(|pl| {
                        pl.internal_conflicts
                            .iter()
                            .map(|pair| {
                                format!(
                                    "{} conflicts with {}",
                                    resolve_name(&pair.mod_a),
                                    resolve_name(&pair.mod_b)
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let unsupported_lines: Vec<String> = plan
                    .as_ref()
                    .map(|pl| {
                        pl.unsupported_targets
                            .iter()
                            .map(|item| format!("{}: {}", resolve_name(&item.mod_id), item.reason))
                            .collect()
                    })
                    .unwrap_or_default();

                PreviewData {
                    game_id: decoded.game_id.clone(),
                    game_name,
                    switches_from,
                    plan,
                    folder_verified,
                    game_busy,
                    install_rows,
                    update_rows,
                    enable_rows,
                    disable_rows,
                    conflict_lines,
                    unsupported_lines,
                }
            })
        },
    );

    let cta = match preview.as_ref() {
        Some(prev) => resolve_apply_cta(
            true,
            prev.plan.as_ref(),
            prev.folder_verified,
            prev.game_busy,
        ),
        None => resolve_apply_cta(false, None, false, false),
    };

    let paste_entity = window_entity.clone();
    let mut body = controls::dialog_body()
        .gap(px(14.0))
        .child(controls::dialog_title("Import Loadout", &p))
        .child(
            v_flex()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(theme::LABEL_WEIGHT)
                        .text_color(p.ink)
                        .child("Loadout share code"),
                )
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono_family.clone())
                                .child(controls::text_field(
                                    &loadout_code_input,
                                    Input::new(&loadout_code_input).disabled(applying),
                                    !applying,
                                    window,
                                    cx,
                                )),
                        )
                        .child(
                            controls::button(
                                "loadout-paste-btn",
                                "Paste",
                                Some(IconName::ClipboardPaste),
                                Tone::Plain,
                                false,
                                applying,
                                &p,
                            )
                            .tooltip(|window, cx| {
                                controls::tooltip("Paste loadout code from clipboard", window, cx)
                            })
                            .on_click(move |_, window, cx| {
                                paste_entity.update(cx, |this, cx| {
                                    this.paste_loadout_from_clipboard(window, cx);
                                });
                            }),
                        ),
                )
                .when_some(dlg_state.decode_error.clone(), |this, err_msg| {
                    this.child(render_banner(
                        IconName::TriangleAlert,
                        err_msg,
                        p.banner_danger_bg,
                        p.banner_danger_border,
                        p.banner_danger_fg,
                    ))
                })
                .when(
                    dlg_state.input_text.trim().is_empty()
                        && dlg_state.decode_error.is_none()
                        && dlg_state.decoded.is_none(),
                    |this| {
                        this.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.muted)
                                .child(EMPTY_CODE_HINT),
                        )
                    },
                ),
        );

    if let Some(prev) = preview {
        let mut preview_col = v_flex().gap(px(10.0));

        // Target game header row.
        preview_col = preview_col.child(
            h_flex()
                .items_center()
                .gap(px(8.0))
                .flex_wrap()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(theme::LABEL_WEIGHT)
                        .text_color(p.ink)
                        .child(prev.game_name.clone()),
                )
                .when_some(prev.switches_from.clone(), |this, from_name| {
                    this.child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(theme::RADIUS_PILL)
                            .bg(p.layer_strong)
                            .border_1()
                            .border_color(p.stroke)
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child(format!("Switches from {from_name}")),
                    )
                }),
        );

        let Some(plan) = prev.plan else {
            preview_col = preview_col.child(render_banner(
                IconName::Info,
                "Catalog is not loaded yet. Refresh the catalog and try again.",
                p.banner_warning_bg,
                p.banner_warning_border,
                p.banner_warning_fg,
            ));
            body = body.child(preview_col);
            return attach_footer(dialog.child(body), applying, cta, window_entity, &p);
        };

        let no_known_targets = !plan.game_in_catalog || plan.target_mod_ids.is_empty();
        if no_known_targets {
            let heading = no_known_targets_heading(&plan);
            if plan.unknown_in_catalog.is_empty() {
                preview_col = preview_col.child(render_banner(
                    IconName::TriangleAlert,
                    heading,
                    p.banner_danger_bg,
                    p.banner_danger_border,
                    p.banner_danger_fg,
                ));
            } else {
                let joined = vec![plan.unknown_in_catalog.join(", ")];
                preview_col = preview_col.child(render_list_banner(
                    IconName::TriangleAlert,
                    heading,
                    &joined,
                    true,
                    &mono_family,
                    p.banner_danger_bg,
                    p.banner_danger_border,
                    p.banner_danger_fg,
                ));
            }
        } else {
            if !prev.folder_verified {
                let pick_entity = window_entity.clone();
                let target_gid = prev.game_id.clone();
                preview_col = preview_col.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(theme::RADIUS_CARD)
                        .bg(p.banner_danger_bg)
                        .border_1()
                        .border_color(p.banner_danger_border)
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(p.banner_danger_fg),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(p.banner_danger_fg)
                                .child(format!(
                                    "Set a valid game folder for {} before applying this loadout.",
                                    prev.game_name
                                )),
                        )
                        .child(
                            controls::button_small(
                                "loadout-pick-folder",
                                "Choose folder…",
                                None,
                                Tone::Plain,
                                false,
                                applying,
                                &p,
                            )
                            .on_click(move |_, window, cx| {
                                pick_entity.update(cx, |this, cx| {
                                    this.pick_game_folder(target_gid.clone(), window, cx);
                                });
                            }),
                        ),
                );
            }

            if prev.game_busy && !applying {
                preview_col = preview_col.child(render_banner(
                    IconName::Info,
                    format!(
                        "Finish active operations for {} before applying this loadout.",
                        prev.game_name
                    ),
                    p.banner_warning_bg,
                    p.banner_warning_border,
                    p.banner_warning_fg,
                ));
            }

            if !prev.conflict_lines.is_empty() {
                preview_col = preview_col.child(render_list_banner(
                    IconName::TriangleAlert,
                    "This loadout contains conflicting mods and cannot be applied:",
                    &prev.conflict_lines,
                    false,
                    &mono_family,
                    p.banner_danger_bg,
                    p.banner_danger_border,
                    p.banner_danger_fg,
                ));
            }

            if !prev.unsupported_lines.is_empty() {
                preview_col = preview_col.child(render_list_banner(
                    IconName::TriangleAlert,
                    "Some mods in this loadout cannot be installed by this version:",
                    &prev.unsupported_lines,
                    false,
                    &mono_family,
                    p.banner_danger_bg,
                    p.banner_danger_border,
                    p.banner_danger_fg,
                ));
            }

            if !plan.unknown_in_catalog.is_empty() {
                let count = plan.unknown_in_catalog.len();
                let noun = if count == 1 { "mod" } else { "mods" };
                let heading = format!(
                    "{count} {noun} in this code are missing from your local catalog and will be skipped — try refreshing the catalog:"
                );
                let joined = vec![plan.unknown_in_catalog.join(", ")];
                preview_col = preview_col.child(render_list_banner(
                    IconName::TriangleAlert,
                    heading,
                    &joined,
                    true,
                    &mono_family,
                    p.banner_warning_bg,
                    p.banner_warning_border,
                    p.banner_warning_fg,
                ));
            }

            let change_count = plan.change_count();
            let matched_count = plan.already_matched.len();
            if change_count > 0 || matched_count > 0 {
                let mut diff_box = v_flex()
                    .id("loadout-diff-scroll")
                    .max_h(px(230.0))
                    .overflow_y_scrollbar()
                    .gap(px(10.0))
                    .p(px(10.0))
                    .rounded(theme::RADIUS_CARD)
                    .bg(p.layer)
                    .border_1()
                    .border_color(p.stroke);

                if !prev.install_rows.is_empty() {
                    diff_box = diff_box.child(render_diff_section(
                        "Install & enable",
                        prev.install_rows.len(),
                        IconName::Plus,
                        p.success,
                        &prev.install_rows,
                        &p,
                    ));
                }

                if !prev.update_rows.is_empty() {
                    diff_box = diff_box.child(render_update_diff_section(
                        &prev.update_rows,
                        &mono_family,
                        &p,
                    ));
                }

                if !prev.enable_rows.is_empty() {
                    diff_box = diff_box.child(render_diff_section(
                        "Enable",
                        prev.enable_rows.len(),
                        IconName::Check,
                        p.success,
                        &prev.enable_rows,
                        &p,
                    ));
                }

                if !prev.disable_rows.is_empty() {
                    diff_box = diff_box.child(render_disable_diff_section(&prev.disable_rows, &p));
                }

                if matched_count > 0 {
                    let noun = if matched_count == 1 { "mod" } else { "mods" };
                    diff_box = diff_box.child(
                        div()
                            .when(change_count > 0, |this| {
                                this.pt(px(8.0)).border_t_1().border_color(p.stroke)
                            })
                            .text_size(px(12.0))
                            .font_features(theme::tabular())
                            .text_color(p.muted)
                            .child(format!("{matched_count} {noun} already match")),
                    );
                }

                preview_col = preview_col.child(diff_box);
            }

            let keep_entity = window_entity.clone();
            preview_col = preview_col.child(
                Checkbox::new("loadout-keep-extra")
                    .checked(dlg_state.keep_extra_mods)
                    .disabled(applying)
                    .label("Keep my other enabled mods")
                    .on_change(move |checked, window, cx| {
                        let next = *checked;
                        keep_entity.update(cx, |this, cx| {
                            this.set_loadout_keep_extra(next, cx);
                        });
                        window.refresh();
                    }),
            );
        }

        body = body.child(preview_col);
    }

    if applying {
        let (step, total, message) = match dlg_state.progress.as_ref() {
            Some(prog) => (prog.step, prog.total, prog.message.clone()),
            None => (0, 0, "Preparing loadout…".to_string()),
        };
        let pct = if total > 0 {
            ((step as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        let step_label = if total > 0 {
            format!("Step {step} of {total}")
        } else {
            "Preparing…".to_string()
        };
        body = body.child(
            v_flex()
                .gap(px(6.0))
                .p(px(10.0))
                .rounded(theme::RADIUS_CARD)
                .bg(p.layer)
                .border_1()
                .border_color(p.stroke)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .font_features(theme::tabular())
                                .text_color(p.ink)
                                .child(step_label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(p.muted)
                                .truncate()
                                .child(message),
                        ),
                )
                .child(
                    Progress::new("loadout-apply-progress")
                        .with_size(Size::XSmall)
                        .color(p.accent)
                        .value(pct)
                        .loading(total == 0),
                ),
        );
    } else if let Some(feedback) = dlg_state.apply_feedback {
        let (icon, msg, bg, border, fg) = match feedback {
            LoadoutApplyFeedback::Cancelled(msg) => (
                IconName::Info,
                msg,
                p.banner_warning_bg,
                p.banner_warning_border,
                p.banner_warning_fg,
            ),
            LoadoutApplyFeedback::Error(msg) => (
                IconName::TriangleAlert,
                msg,
                p.banner_danger_bg,
                p.banner_danger_border,
                p.banner_danger_fg,
            ),
        };
        body = body.child(render_banner(icon, msg, bg, border, fg));
    }

    attach_footer(dialog.child(body), applying, cta, window_entity, &p)
}

#[derive(Clone)]
struct PreviewData {
    game_id: String,
    game_name: String,
    switches_from: Option<String>,
    plan: Option<LoadoutPlan>,
    folder_verified: bool,
    game_busy: bool,
    install_rows: Vec<String>,
    update_rows: Vec<(String, String)>,
    enable_rows: Vec<String>,
    disable_rows: Vec<(String, Option<String>)>,
    conflict_lines: Vec<String>,
    unsupported_lines: Vec<String>,
}

fn no_known_targets_heading(plan: &LoadoutPlan) -> String {
    if !plan.game_in_catalog {
        format!(
            "Game \"{}\" is not in your catalog. Refresh the catalog and try again.",
            plan.game_id
        )
    } else {
        "This loadout references mods not found in your catalog. Refresh the catalog and try again."
            .to_string()
    }
}

fn attach_footer(
    dialog: Dialog,
    applying: bool,
    cta: ApplyCtaState,
    window_entity: Entity<RainstallerWindow>,
    p: &ShellPalette,
) -> Dialog {
    let apply_on_enter = should_apply_loadout_on_enter(applying, cta.disabled);
    let ok_entity = window_entity.clone();
    let dialog = dialog.on_ok(move |_, window, cx| {
        if apply_on_enter {
            ok_entity.update(cx, |this, cx| {
                this.apply_import_loadout(window, cx);
            });
        }
        // Keep the dialog open to show progress when applying and avoid silent dismiss otherwise.
        false
    });
    if applying {
        let cancel_entity = window_entity;
        dialog.footer(
            controls::dialog_footer(p).child(
                controls::button(
                    "loadout-cancel-apply",
                    "Cancel",
                    None,
                    Tone::Plain,
                    false,
                    false,
                    p,
                )
                .min_w(px(controls::DIALOG_ACTION_MIN_W))
                .on_click(move |_, _, cx| {
                    cancel_entity.update(cx, |this, cx| {
                        this.cancel_import_loadout(cx);
                    });
                }),
            ),
        )
    } else {
        let close_entity = window_entity.clone();
        let apply_entity = window_entity;
        dialog.footer(
            controls::dialog_footer(p)
                .child(
                    controls::button(
                        "loadout-apply",
                        cta.label,
                        None,
                        Tone::Accent,
                        false,
                        cta.disabled,
                        p,
                    )
                    .min_w(px(controls::DIALOG_ACTION_MIN_W))
                    .on_click(move |_, window, cx| {
                        apply_entity.update(cx, |this, cx| {
                            this.apply_import_loadout(window, cx);
                        });
                    }),
                )
                .child(
                    controls::button(
                        "loadout-close",
                        "Cancel",
                        None,
                        Tone::Plain,
                        false,
                        false,
                        p,
                    )
                    .min_w(px(controls::DIALOG_ACTION_MIN_W))
                    .on_click(move |_, _, cx| {
                        close_entity.update(cx, |this, cx| {
                            this.dismiss_import_loadout_dialog(cx);
                        });
                    }),
                ),
        )
    }
}

fn render_banner(
    icon: IconName,
    message: impl Into<SharedString>,
    bg: Hsla,
    border: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(theme::RADIUS_CARD)
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(
            Icon::new(icon)
                .size(px(14.0))
                .mt(px(1.0))
                .flex_shrink_0()
                .text_color(fg),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .text_color(fg)
                .child(message.into()),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_list_banner(
    icon: IconName,
    heading: impl Into<SharedString>,
    items: &[String],
    mono: bool,
    mono_family: &SharedString,
    bg: Hsla,
    border: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    let mono_family = mono_family.clone();
    v_flex()
        .gap(px(4.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(theme::RADIUS_CARD)
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(
            h_flex()
                .items_start()
                .gap(px(8.0))
                .child(
                    Icon::new(icon)
                        .size(px(14.0))
                        .mt(px(1.0))
                        .flex_shrink_0()
                        .text_color(fg),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(fg)
                        .child(heading.into()),
                ),
        )
        .children(items.iter().map(|line| {
            div()
                .pl(px(22.0))
                .when(mono, |d| {
                    d.font_family(mono_family.clone()).text_size(px(11.0))
                })
                .when(!mono, |d| d.text_size(px(12.0)))
                .text_color(fg)
                .child(line.clone())
        }))
}

fn render_diff_heading(
    title: &'static str,
    count: usize,
    p: &ShellPalette,
) -> impl IntoElement + use<> {
    div()
        .text_size(px(11.5))
        .font_weight(theme::LABEL_WEIGHT)
        .font_features(theme::tabular())
        .text_color(p.muted)
        .child(format!("{title} ({count})"))
}

fn render_diff_section(
    title: &'static str,
    count: usize,
    icon: IconName,
    icon_color: Hsla,
    names: &[String],
    p: &ShellPalette,
) -> impl IntoElement + use<> {
    let ink = p.ink;
    v_flex()
        .gap(px(4.0))
        .child(render_diff_heading(title, count, p))
        .children(names.iter().map(|name| {
            h_flex()
                .items_center()
                .gap(px(8.0))
                .min_h(px(20.0))
                .child(
                    Icon::new(icon)
                        .size(px(13.0))
                        .flex_shrink_0()
                        .text_color(icon_color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(ink)
                        .truncate()
                        .child(name.clone()),
                )
        }))
}

fn render_update_diff_section(
    rows: &[(String, String)],
    mono_family: &SharedString,
    p: &ShellPalette,
) -> impl IntoElement + use<> {
    let ink = p.ink;
    let accent = p.accent;
    let muted = p.muted;
    let mono_family = mono_family.clone();
    v_flex()
        .gap(px(4.0))
        .child(render_diff_heading("Update & enable", rows.len(), p))
        .children(rows.iter().map(|(name, arrow)| {
            h_flex()
                .items_center()
                .gap(px(8.0))
                .min_h(px(20.0))
                .child(
                    Icon::new(IconName::ArrowUp)
                        .size(px(13.0))
                        .flex_shrink_0()
                        .text_color(accent),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.5))
                        .text_color(ink)
                        .truncate()
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(mono_family.clone())
                        .font_features(theme::tabular())
                        .text_size(px(11.5))
                        .text_color(muted)
                        .child(arrow.clone()),
                )
        }))
}

fn render_disable_diff_section(
    rows: &[(String, Option<String>)],
    p: &ShellPalette,
) -> impl IntoElement + use<> {
    let ink = p.ink;
    let warning = p.warning;
    let muted = p.muted;
    v_flex()
        .gap(px(4.0))
        .child(render_diff_heading("Disable", rows.len(), p))
        .children(rows.iter().map(|(name, reason)| {
            h_flex()
                .items_start()
                .gap(px(8.0))
                .min_h(px(20.0))
                .child(
                    Icon::new(IconName::Minus)
                        .size(px(13.0))
                        .mt(px(3.0))
                        .flex_shrink_0()
                        .text_color(warning),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(ink)
                                .truncate()
                                .child(name.clone()),
                        )
                        .when_some(reason.clone(), |d, text| {
                            d.child(div().text_size(px(11.5)).text_color(muted).child(text))
                        }),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainstaller_core::{LoadoutConflictPair, LoadoutUnsupportedItem, LoadoutUpdateItem};

    fn base_plan() -> LoadoutPlan {
        LoadoutPlan {
            game_id: "gtfo".into(),
            keep_extra_mods: false,
            game_in_catalog: true,
            target_mod_ids: vec!["gtfo-a".into()],
            install_and_enable: Vec::new(),
            update_and_enable: Vec::new(),
            enable: Vec::new(),
            disable: Vec::new(),
            already_matched: Vec::new(),
            unknown_in_catalog: Vec::new(),
            internal_conflicts: Vec::new(),
            unsupported_targets: Vec::new(),
        }
    }

    #[test]
    fn resolve_apply_cta_covers_full_matrix() {
        assert_eq!(
            resolve_apply_cta(false, None, false, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let mut unknown_game = base_plan();
        unknown_game.game_in_catalog = false;
        assert_eq!(
            resolve_apply_cta(true, Some(&unknown_game), true, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let mut no_targets = base_plan();
        no_targets.target_mod_ids.clear();
        no_targets.install_and_enable.push("gtfo-a".into());
        assert_eq!(
            resolve_apply_cta(true, Some(&no_targets), true, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let mut one_change = base_plan();
        one_change.install_and_enable.push("gtfo-a".into());
        assert_eq!(
            resolve_apply_cta(true, Some(&one_change), false, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        assert_eq!(
            resolve_apply_cta(true, Some(&one_change), true, true),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let mut conflicted = one_change.clone();
        conflicted.internal_conflicts.push(LoadoutConflictPair {
            mod_a: "gtfo-a".into(),
            mod_b: "gtfo-b".into(),
        });
        assert_eq!(
            resolve_apply_cta(true, Some(&conflicted), true, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let mut unsupported = one_change.clone();
        unsupported
            .unsupported_targets
            .push(LoadoutUnsupportedItem {
                mod_id: "gtfo-a".into(),
                reason: "requires Rainstaller >= 9.0.0".into(),
            });
        assert_eq!(
            resolve_apply_cta(true, Some(&unsupported), true, false),
            ApplyCtaState {
                label: "Apply Loadout".into(),
                disabled: true,
            }
        );

        let empty_changes = base_plan();
        assert_eq!(
            resolve_apply_cta(true, Some(&empty_changes), true, false),
            ApplyCtaState {
                label: "Already matches this loadout".into(),
                disabled: true,
            }
        );

        assert_eq!(
            resolve_apply_cta(true, Some(&one_change), true, false),
            ApplyCtaState {
                label: "Apply Loadout (1 change)".into(),
                disabled: false,
            }
        );

        let mut multi = base_plan();
        multi.install_and_enable.push("gtfo-a".into());
        multi.update_and_enable.push(LoadoutUpdateItem {
            mod_id: "gtfo-b".into(),
            from_version: "1.0.0".into(),
            to_version: "1.1.0".into(),
            was_enabled: true,
        });
        multi.enable.push("gtfo-c".into());
        assert_eq!(
            resolve_apply_cta(true, Some(&multi), true, false),
            ApplyCtaState {
                label: "Apply Loadout (3 changes)".into(),
                disabled: false,
            }
        );
    }

    #[test]
    fn format_apply_loadout_toast_formats_all_partial_and_empty() {
        let all = LoadoutApplyResult {
            installed: vec!["a".into(), "b".into()],
            updated: vec!["c".into()],
            enabled: vec!["d".into()],
            disabled: vec!["e".into()],
            notices: Vec::new(),
        };
        assert_eq!(
            format_apply_loadout_toast("GTFO", &all),
            "Applied GTFO loadout: 2 installed, 1 updated, 1 enabled, 1 disabled"
        );

        let partial = LoadoutApplyResult {
            installed: vec!["a".into()],
            disabled: vec!["b".into(), "c".into()],
            ..LoadoutApplyResult::default()
        };
        assert_eq!(
            format_apply_loadout_toast("GTFO", &partial),
            "Applied GTFO loadout: 1 installed, 2 disabled"
        );

        assert_eq!(
            format_apply_loadout_toast("GTFO", &LoadoutApplyResult::default()),
            "GTFO already matches this loadout"
        );
    }

    #[test]
    fn format_disable_reason_handles_all_variants() {
        let resolve = |id: &str| match id {
            "gtfo-x" => "Alpha".to_string(),
            "gtfo-y" => "Beta".to_string(),
            other => other.to_string(),
        };

        assert_eq!(
            format_disable_reason(&LoadoutDisableReason::ExtraMod, resolve),
            None
        );
        assert_eq!(
            format_disable_reason(
                &LoadoutDisableReason::ConflictsWith {
                    target_ids: vec!["gtfo-x".into(), "gtfo-y".into()],
                },
                resolve,
            ),
            Some("Conflicts with Alpha, Beta".into())
        );
        assert_eq!(
            format_disable_reason(
                &LoadoutDisableReason::DependsOnConflicting {
                    conflicting_mod_ids: vec!["gtfo-x".into()],
                },
                resolve,
            ),
            Some("Depends on conflicting Alpha".into())
        );
    }

    #[test]
    fn friendly_decode_error_provides_actionable_guidance() {
        let bad_prefix = friendly_decode_error(&AppError::InvalidInput(
            "Loadout code must start with \"RAIN1-\"".into(),
        ));
        assert!(bad_prefix.contains("RAIN1-"));
        assert!(bad_prefix.to_ascii_lowercase().contains("copy"));

        let bad_crc = friendly_decode_error(&AppError::InvalidInput(
            "Loadout code checksum mismatch".into(),
        ));
        assert!(bad_crc.to_ascii_lowercase().contains("checksum"));
        assert!(bad_crc.to_ascii_lowercase().contains("fresh"));

        let oversized = friendly_decode_error(&AppError::InvalidInput(
            "Loadout payload exceeds 65536 bytes".into(),
        ));
        assert!(oversized.to_ascii_lowercase().contains("large"));
        assert!(oversized.to_ascii_lowercase().contains("smaller"));

        let oversized_chars = friendly_decode_error(&AppError::InvalidInput(
            "Loadout code exceeds maximum length of 131072 characters".into(),
        ));
        assert!(oversized_chars.to_ascii_lowercase().contains("128 kib"));
        assert!(oversized_chars.to_ascii_lowercase().contains("smaller"));

        let trailing = friendly_decode_error(&AppError::InvalidInput(
            "Loadout payload contains trailing bytes after compressed stream".into(),
        ));
        assert!(trailing.to_ascii_lowercase().contains("extra data"));
        assert!(trailing.contains("RAIN1-"));

        let empty = friendly_decode_error(&AppError::InvalidInput(
            "Loadout code contains no mods".into(),
        ));
        assert!(empty.to_ascii_lowercase().contains("no mods"));
        assert!(empty.to_ascii_lowercase().contains("enable"));
    }

    #[test]
    fn resolve_preview_snapshot_freezes_while_applying_and_resumes_when_idle() {
        let mut cached: Option<Vec<&str>> = None;
        let mut computes = 0usize;

        // Idle computes and caches the initial diff snapshot.
        let initial = resolve_preview_snapshot(false, true, &mut cached, || {
            computes += 1;
            Some(vec!["install-a", "install-b"])
        });
        assert_eq!(initial, Some(vec!["install-a", "install-b"]));
        assert_eq!(computes, 1);

        // While applying, StateChanged re-renders reuse the frozen snapshot without recomputing.
        let during_apply = resolve_preview_snapshot(true, true, &mut cached, || {
            computes += 1;
            Some(vec!["already-matched"])
        });
        assert_eq!(during_apply, Some(vec!["install-a", "install-b"]));
        assert_eq!(computes, 1);

        // Once applying ends (cancel/error retry), live recomputation resumes immediately.
        let after_cancel = resolve_preview_snapshot(false, true, &mut cached, || {
            computes += 1;
            Some(vec!["install-b"])
        });
        assert_eq!(after_cancel, Some(vec!["install-b"]));
        assert_eq!(computes, 2);

        // Clearing decoded input drops the cached preview.
        let cleared = resolve_preview_snapshot(false, false, &mut cached, || {
            computes += 1;
            Some(vec!["unexpected"])
        });
        assert_eq!(cleared, None);
        assert_eq!(cached, None);
        assert_eq!(computes, 2);

        // Entering apply with an empty cache computes once and then freezes.
        let first_apply = resolve_preview_snapshot(true, true, &mut cached, || {
            computes += 1;
            Some(vec!["install-c"])
        });
        let second_apply = resolve_preview_snapshot(true, true, &mut cached, || {
            computes += 1;
            Some(vec!["already-matched"])
        });
        assert_eq!(first_apply, Some(vec!["install-c"]));
        assert_eq!(second_apply, Some(vec!["install-c"]));
        assert_eq!(computes, 3);
    }

    #[test]
    fn no_known_targets_heading_distinguishes_unknown_game_vs_unknown_mods() {
        let mut unknown_game = base_plan();
        unknown_game.game_id = "unlisted-game".into();
        unknown_game.game_in_catalog = false;
        let game_msg = no_known_targets_heading(&unknown_game);
        assert!(game_msg.contains("unlisted-game"));
        assert!(game_msg.contains("not in your catalog"));

        let mut unknown_mods = base_plan();
        unknown_mods.target_mod_ids.clear();
        let mods_msg = no_known_targets_heading(&unknown_mods);
        assert!(mods_msg.contains("references mods not found"));
    }

    #[test]
    fn loadout_dialog_enter_applies_only_when_idle_and_enabled() {
        assert!(should_apply_loadout_on_enter(false, false));
        assert!(!should_apply_loadout_on_enter(false, true));
        assert!(!should_apply_loadout_on_enter(true, false));
        assert!(!should_apply_loadout_on_enter(true, true));
    }
}
