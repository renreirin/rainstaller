use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
    assets::IconName,
    base::{FocusTrapElement as _, Presence, motion::transition},
    component::{
        ActiveTheme as _, Icon, Sizable as _, Size, h_flex, progress::Progress,
        scroll::ScrollableElement as _, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus, ModStatus};

use crate::{
    controls::{self, Tone},
    mod_list,
    state::{self, AppModel, MergedModItem, OpsModel, UpdateDialogMode},
    theme,
    window::RainstallerWindow,
};

pub const INSPECTOR_WIDTH: Pixels = px(360.0);
pub const INSPECTOR_OVERLAY_CENTER: f32 = 860.0;
pub const INSPECTOR_OVERLAY_ENTER: f32 = 848.0;
pub const INSPECTOR_OVERLAY_EXIT: f32 = 872.0;

pub fn resolve_inspector_overlay_mode(current: Option<bool>, content_width: f32) -> bool {
    if !content_width.is_finite() || content_width <= 0.0 {
        return current.unwrap_or(false);
    }
    match current {
        None => content_width < INSPECTOR_OVERLAY_CENTER,
        Some(false) => content_width < INSPECTOR_OVERLAY_ENTER,
        Some(true) => content_width < INSPECTOR_OVERLAY_EXIT,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFocusTransition {
    None,
    CaptureAndFocusOverlay,
    RestoreAndClearReturn,
    ClearReturnOnly,
}

/// Resolve focus handoff for the narrow-viewport overlay inspector across open, nested modal,
/// resize-to-side-by-side, and close transitions.
pub fn resolve_overlay_focus_transition(
    was_active: bool,
    now_overlay_open: bool,
    inspector_still_open: bool,
    dialog_open: bool,
) -> OverlayFocusTransition {
    if !was_active && now_overlay_open && !dialog_open {
        OverlayFocusTransition::CaptureAndFocusOverlay
    } else if was_active && !now_overlay_open {
        if !inspector_still_open && !dialog_open {
            OverlayFocusTransition::RestoreAndClearReturn
        } else {
            OverlayFocusTransition::ClearReturnOnly
        }
    } else {
        OverlayFocusTransition::None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppUpdateCtaAction {
    None,
    CheckForUpdate,
    OpenUpdateDialog,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AppUpdateCtaState {
    pub label: &'static str,
    pub icon: IconName,
    pub tone: Tone,
    pub loading: bool,
    pub disabled: bool,
    pub action: AppUpdateCtaAction,
}

pub(crate) fn app_update_cta_state(status: &AppUpdateStatus) -> AppUpdateCtaState {
    match status {
        AppUpdateStatus::Idle | AppUpdateStatus::UpToDate { .. } => AppUpdateCtaState {
            label: "Check for updates",
            icon: IconName::RefreshCw,
            tone: Tone::Plain,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::CheckForUpdate,
        },
        AppUpdateStatus::Checking => AppUpdateCtaState {
            label: "Checking…",
            icon: IconName::RefreshCw,
            tone: Tone::Plain,
            loading: true,
            disabled: true,
            action: AppUpdateCtaAction::None,
        },
        AppUpdateStatus::Available(_) => AppUpdateCtaState {
            label: "View update",
            icon: IconName::ArrowDownToLine,
            tone: Tone::Accent,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::OpenUpdateDialog,
        },
        AppUpdateStatus::Downloading { .. } => AppUpdateCtaState {
            label: "View download",
            icon: IconName::ArrowDownToLine,
            tone: Tone::Plain,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::OpenUpdateDialog,
        },
        AppUpdateStatus::Ready(_) => AppUpdateCtaState {
            label: "Restart to update",
            icon: IconName::ArrowDownToLine,
            tone: Tone::Accent,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::OpenUpdateDialog,
        },
        AppUpdateStatus::Installing => AppUpdateCtaState {
            label: "Installing…",
            icon: IconName::ArrowDownToLine,
            tone: Tone::Plain,
            loading: true,
            disabled: true,
            action: AppUpdateCtaAction::None,
        },
        AppUpdateStatus::Failed {
            retryable_info: Some(_),
            ..
        } => AppUpdateCtaState {
            label: "View update",
            icon: IconName::ArrowDownToLine,
            tone: Tone::Plain,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::OpenUpdateDialog,
        },
        AppUpdateStatus::Failed {
            retryable_info: None,
            ..
        } => AppUpdateCtaState {
            label: "Retry update check",
            icon: IconName::RefreshCw,
            tone: Tone::Plain,
            loading: false,
            disabled: false,
            action: AppUpdateCtaAction::CheckForUpdate,
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_inspector(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    files_open: bool,
    overlay: bool,
    overlay_focus: &FocusHandle,
    close_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (want_open, has_selected) = {
        let app = app_entity.read(cx);
        let has_selected = app.has_selected_mod();
        (app.inspector_open && has_selected, has_selected)
    };
    let presence = Presence::new("mod-inspector", want_open)
        .transition(theme::transition_slow(cx))
        .sample(window, cx);
    if !presence.should_render() || !has_selected {
        return None;
    }
    let progress = presence.progress.clamp(0.0, 1.0);

    let (item, op, game_locked, game_launching, dep_lookup, verify_result, app_update_status) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let game_id = app.selected_game_id.as_deref()?;
        let mod_id = app.selected_mod_id.as_deref()?;
        let merged = app.merged_mods(game_id);
        let item = merged.iter().find(|m| m.id == mod_id)?.clone();
        let op = ops.op_for_game(&item.game_id, &item.id).cloned();
        let game_locked = ops.is_game_locked(&item.game_id);
        let game_launching = ops.is_launching(&item.game_id);
        let dep_lookup: HashMap<String, MergedModItem> = if item.requires.is_empty()
            && item.recommends.is_empty()
            && item.active_conflicts.is_empty()
        {
            HashMap::new()
        } else {
            merged
                .iter()
                .filter(|m| m.id != item.id)
                .map(|m| (m.id.clone(), m.clone()))
                .collect()
        };
        let verify_result = app.verify_result(&item.game_id, &item.id).cloned();
        let app_update_status = app.app_update_status.clone();
        (
            item,
            op,
            game_locked,
            game_launching,
            dep_lookup,
            verify_result,
            app_update_status,
        )
    };
    let op = op.as_ref();
    let verify_result = verify_result.as_ref();
    let med = theme::transition_med();
    let prog_op = transition(
        (
            SharedString::from(format!("insp-prog-op-{}", item.id)),
            "op",
        ),
        if op.is_some() { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let files_t = transition(
        (
            SharedString::from(format!("insp-files-{}", item.id)),
            "fade",
        ),
        if files_open { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let verify_t = transition(
        (
            SharedString::from(format!("insp-verify-{}", item.id)),
            "fade",
        ),
        if verify_result.is_some() {
            1.0_f32
        } else {
            0.0_f32
        },
        med,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();
    let hover = p.hover;
    let press = p.press;

    let is_busy = op.is_some();
    let (action_disabled, switch_disabled) = mod_list::row_controls_disabled(
        is_busy,
        game_locked,
        mod_list::is_blocked(&item),
        item.enabled,
    );
    let is_verifying = op.is_some_and(|op| op.stage.eq_ignore_ascii_case("verifying"));
    let is_repairing = op.is_some_and(|op| op.stage.eq_ignore_ascii_case("repairing"));
    let has_progress = op.is_some_and(|op| op.progress.is_some());
    let is_downloading =
        has_progress || op.is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();

    let (tile_bg, tile_border, tile_fg) = match item.status {
        ModStatus::MissingPayload if is_installed => {
            (p.badge_danger_bg, p.banner_danger_border, p.danger)
        }
        ModStatus::Drifted if is_installed => {
            (p.banner_warning_bg, p.banner_warning_border, p.warning)
        }
        _ if item.enabled => (p.accent_soft_bg, p.stroke, p.accent),
        _ => (p.layer_strong, p.stroke, p.muted),
    };

    let version_line = if item.has_update && is_installed {
        let from = state::format_version(item.installed_version.as_deref().unwrap_or(""));
        let to = state::format_version(&item.version);
        format!("{from} → {to}")
    } else {
        state::format_version(
            item.installed_version
                .as_deref()
                .unwrap_or(item.version.as_str()),
        )
    };

    let conflict_names: Vec<String> = if item.active_conflicts.is_empty() {
        Vec::new()
    } else {
        item.active_conflicts
            .iter()
            .map(|id| {
                dep_lookup
                    .get(id)
                    .map_or_else(|| id.clone(), |m| m.name.clone())
            })
            .collect()
    };
    let switch_tip = mod_list::disabled_action_tooltip(
        is_busy,
        game_launching,
        game_locked,
        &item,
        &conflict_names,
        !item.enabled,
    );
    let maint_disabled_tip = mod_list::disabled_action_tooltip(
        is_busy,
        game_launching,
        game_locked,
        &item,
        &conflict_names,
        false,
    );
    let close_view = view.clone();
    let scrim_view = view.clone();
    let switch_view = view.clone();
    let switch_gid = item.game_id.clone();
    let switch_mid = item.id.clone();
    let action_btn = mod_list::render_contextual_action(
        view.clone(),
        &item,
        is_busy,
        is_downloading,
        game_locked,
        game_launching,
        &conflict_names,
        "insp",
        true,
        &p,
    );

    let about_text =
        if let Some(desc) = item.description.as_deref().filter(|s| !s.trim().is_empty()) {
            desc.to_string()
        } else if !item.summary.trim().is_empty() {
            item.summary.clone()
        } else if item.unlisted {
            "No longer in the catalog. You can still toggle or uninstall it locally.".to_string()
        } else {
            "No description provided.".to_string()
        };

    let files = item
        .installed
        .as_ref()
        .map(|i| i.files.as_slice())
        .unwrap_or(&[]);
    let files_toggle_view = view.clone();

    let header = v_flex()
        .flex_shrink_0()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(12.0))
        .gap(px(10.0))
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(12.0))
                        .items_start()
                        .child(
                            h_flex()
                                .w(px(38.0))
                                .h(px(38.0))
                                .flex_shrink_0()
                                .rounded(theme::RADIUS_CARD)
                                .bg(tile_bg)
                                .border_1()
                                .border_color(tile_border)
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(mod_list::role_icon(item.role.as_deref()))
                                        .size(px(18.0))
                                        .text_color(tile_fg),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .font_family(theme::DISPLAY_FONT)
                                        .text_size(px(18.0))
                                        .font_weight(theme::LABEL_WEIGHT)
                                        .text_color(p.ink)
                                        .child(item.name.clone()),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .when_some(
                                            item.author.as_deref().filter(|a| !a.trim().is_empty()),
                                            |this, author| {
                                                this.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(p.muted)
                                                        .child(author.to_string()),
                                                )
                                            },
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_family.clone())
                                                .font_features(theme::tabular())
                                                .text_size(px(12.0))
                                                .text_color(p.muted)
                                                .child(version_line),
                                        ),
                                ),
                        ),
                )
                .child(
                    controls::button_small(
                        "close-inspector",
                        "",
                        Some(IconName::Close),
                        Tone::Ghost,
                        false,
                        false,
                        &p,
                    )
                    .track_focus(close_focus)
                    .accessibility_label("Close inspector")
                    .tooltip(|window, cx| controls::tooltip("Close inspector (Esc)", window, cx))
                    .on_click(move |_, window, cx| {
                        close_view.update(cx, |this, cx| {
                            this.close_inspector(window, cx);
                        });
                    }),
                ),
        )
        .child(
            h_flex()
                .gap(px(5.0))
                .flex_wrap()
                .when_some(mod_list::role_label(item.role.as_deref()), |this, label| {
                    this.child(mod_list::pill(
                        label,
                        p.badge_neutral_bg,
                        p.badge_neutral_fg,
                    ))
                })
                .when(is_installed && item.status == ModStatus::Ok, |this| {
                    if item.enabled {
                        this.child(mod_list::pill(
                            "Enabled",
                            p.badge_success_bg,
                            p.badge_success_fg,
                        ))
                    } else {
                        this.child(mod_list::pill(
                            "Disabled",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                        ))
                    }
                })
                .when(is_installed && item.status == ModStatus::Drifted, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-drifted-pill-{}", item.id),
                        "Drifted",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Drifted,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(
                    is_installed && item.status == ModStatus::MissingPayload,
                    |this| {
                        this.child(mod_list::pill_with_tooltip(
                            format!("insp-missing-pill-{}", item.id),
                            "Missing files",
                            p.badge_danger_bg,
                            p.badge_danger_fg,
                            mod_list::mod_pill_tooltip(
                                mod_list::ModPillKind::MissingPayload,
                                &item,
                                &conflict_names,
                            ),
                        ))
                    },
                )
                .when(item.unlisted, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-unlisted-pill-{}", item.id),
                        "Unlisted",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Unlisted,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(item.unsupported_strategy, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-unsupported-pill-{}", item.id),
                        "Unsupported",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Unsupported,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(item.requires_app_update, |this| {
                    let label = match item.min_app_version.as_deref() {
                        Some(v) if !v.is_empty() => format!("Requires v{v}"),
                        _ => "Update app".into(),
                    };
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-app-update-pill-{}", item.id),
                        label,
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::RequiresAppUpdate,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(!item.active_conflicts.is_empty(), |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-conflicts-pill-{}", item.id),
                        "Conflicts",
                        p.badge_danger_bg,
                        p.badge_danger_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Conflicts,
                            &item,
                            &conflict_names,
                        ),
                    ))
                }),
        );

    let status_card = v_flex()
        .p(px(14.0))
        .gap(px(10.0))
        .rounded(theme::RADIUS_CARD)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(if is_installed {
                    h_flex()
                        .gap(px(10.0))
                        .items_center()
                        .child(
                            controls::switch(
                                SharedString::from(format!("insp-sw-{}", item.id)),
                                format!("Toggle {}", item.name),
                                item.enabled,
                                switch_disabled,
                                move |enable, _, cx| {
                                    let gid = switch_gid.clone();
                                    let mid = switch_mid.clone();
                                    switch_view.update(cx, |this, cx| {
                                        this.toggle_mod(gid, mid, enable, false, cx);
                                    });
                                },
                                window,
                                cx,
                            )
                            .when_some(switch_tip, |s, tip| {
                                s.tooltip(move |window, cx| {
                                    controls::tooltip(tip.clone(), window, cx)
                                })
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child(if item.enabled { "Enabled" } else { "Disabled" }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(13.0))
                        .text_color(p.muted)
                        .child("Not installed")
                        .into_any_element()
                })
                .when_some(action_btn, |this, btn| this.child(btn)),
        )
        .when_some(op, |this, op| {
            this.child(
                v_flex()
                    .gap(px(6.0))
                    .opacity(prog_op)
                    .child(
                        Progress::new(SharedString::from(format!("insp-prog-{}", item.id)))
                            .with_size(Size::XSmall)
                            .color(p.accent)
                            .value(op.percent as f32)
                            .loading(!has_progress),
                    )
                    .child(
                        div()
                            .font_family(mono_family.clone())
                            .font_features(theme::tabular())
                            .text_size(px(11.0))
                            .text_color(p.accent)
                            .child(mod_list::op_readout(op)),
                    ),
            )
        });

    let about_card = v_flex()
        .p(px(14.0))
        .gap(px(8.0))
        .rounded(theme::RADIUS_CARD)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(theme::LABEL_WEIGHT)
                .text_color(p.muted)
                .child("About"),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(p.ink)
                .child(about_text),
        )
        .when(!item.tags.is_empty(), |this| {
            this.child(
                h_flex()
                    .gap(px(5.0))
                    .flex_wrap()
                    .children(item.tags.iter().map(|tag| {
                        mod_list::pill(tag.clone(), p.badge_neutral_bg, p.badge_neutral_fg)
                    })),
            )
        });

    let deps_card = (!item.requires.is_empty()).then(|| {
        let dep_count = item.requires.len();
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(p.layer)
            .border_1()
            .border_color(p.stroke)
            .overflow_hidden()
            .child(
                h_flex()
                    .px(px(14.0))
                    .py(px(10.0))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.stroke)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.muted)
                            .child("Dependencies"),
                    )
                    .child(mod_list::mono_pill(
                        dep_count.to_string(),
                        p.badge_neutral_bg,
                        p.badge_neutral_fg,
                        cx,
                    )),
            )
            .children(item.requires.iter().enumerate().map(|(ix, dep_id)| {
                let resolved = dep_lookup.get(dep_id);
                let (dep_name, dep_status, status_bg, status_fg, dep_icon, clickable) =
                    match resolved {
                        Some(m) if m.enabled => (
                            m.name.clone(),
                            "Enabled",
                            p.badge_success_bg,
                            p.badge_success_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) if m.installed.is_some() => (
                            m.name.clone(),
                            "Disabled",
                            p.badge_warning_bg,
                            p.badge_warning_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) => (
                            m.name.clone(),
                            "Not installed",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        None => (
                            dep_id.clone(),
                            "Not in catalog",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                            IconName::Puzzle,
                            false,
                        ),
                    };
                let dep_view = view.clone();
                let target_id = dep_id.clone();

                let mut row = h_flex()
                    .id(SharedString::from(format!(
                        "insp-dep-{}-{}",
                        item.id, dep_id
                    )))
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .gap(px(10.0))
                    .items_center()
                    .justify_between()
                    .when(ix > 0, |this| this.border_t_1().border_color(p.stroke));

                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .on_click(move |_, _, cx| {
                            let target_id = target_id.clone();
                            dep_view.update(cx, |this, cx| {
                                this.select_mod(target_id, cx);
                            });
                        });
                }

                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(10.0))
                        .items_center()
                        .child(
                            Icon::new(dep_icon)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child(dep_name),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .flex_shrink_0()
                        .child(mod_list::pill(dep_status, status_bg, status_fg))
                        .when(clickable, |this| {
                            this.child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(13.0))
                                    .text_color(p.faint),
                            )
                        }),
                )
            }))
    });

    let recommends_card = (!item.recommends.is_empty()).then(|| {
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(p.layer)
            .border_1()
            .border_color(p.stroke)
            .overflow_hidden()
            .child(
                h_flex()
                    .px(px(14.0))
                    .py(px(10.0))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(p.stroke)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.muted)
                            .child("Recommended"),
                    )
                    .child(mod_list::mono_pill(
                        item.recommends.len().to_string(),
                        p.badge_neutral_bg,
                        p.badge_neutral_fg,
                        cx,
                    )),
            )
            .children(item.recommends.iter().enumerate().map(|(ix, rec_id)| {
                let resolved = dep_lookup.get(rec_id);
                let (rec_name, rec_status, status_bg, status_fg, rec_icon, clickable) =
                    match resolved {
                        Some(m) if m.enabled => (
                            m.name.clone(),
                            "Enabled",
                            p.badge_success_bg,
                            p.badge_success_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) if m.installed.is_some() => (
                            m.name.clone(),
                            "Disabled",
                            p.badge_warning_bg,
                            p.badge_warning_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) => (
                            m.name.clone(),
                            "Not installed",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        None => (
                            rec_id.clone(),
                            "Not in catalog",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                            IconName::Puzzle,
                            false,
                        ),
                    };
                let rec_view = view.clone();
                let target_id = rec_id.clone();
                let mut row = h_flex()
                    .id(SharedString::from(format!(
                        "insp-rec-{}-{}",
                        item.id, rec_id
                    )))
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .gap(px(10.0))
                    .items_center()
                    .justify_between()
                    .when(ix > 0, |this| this.border_t_1().border_color(p.stroke));
                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .on_click(move |_, _, cx| {
                            let target_id = target_id.clone();
                            rec_view.update(cx, |this, cx| {
                                this.select_mod(target_id, cx);
                            });
                        });
                }
                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(10.0))
                        .items_center()
                        .child(
                            Icon::new(rec_icon)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child(rec_name),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .flex_shrink_0()
                        .child(mod_list::pill(rec_status, status_bg, status_fg))
                        .when(clickable, |this| {
                            this.child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(13.0))
                                    .text_color(p.faint),
                            )
                        }),
                )
            }))
    });

    let app_update_banner = item.requires_app_update.then(|| {
        let cta = app_update_cta_state(&app_update_status);
        let update_view = view.clone();
        let message = match item
            .min_app_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(min) => format!(
                "Requires Rainstaller v{} or newer (current: v{}).",
                state::normalize_version_tag(min),
                state::normalize_version_tag(APP_VERSION)
            ),
            None => "Requires a newer version of Rainstaller.".to_string(),
        };

        v_flex()
            .px(px(14.0))
            .py(px(10.0))
            .gap(px(8.0))
            .rounded(theme::RADIUS_CARD)
            .bg(p.banner_warning_bg)
            .border_1()
            .border_color(p.banner_warning_border)
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_start()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(14.0))
                            .flex_shrink_0()
                            .mt(px(1.0))
                            .text_color(p.banner_warning_fg),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(p.banner_warning_fg)
                            .child(message),
                    ),
            )
            .child(
                h_flex().justify_start().child(
                    controls::button_small(
                        SharedString::from(format!("insp-app-update-cta-{}", item.id)),
                        cta.label,
                        Some(cta.icon),
                        cta.tone,
                        cta.loading,
                        cta.disabled,
                        &p,
                    )
                    .on_click(move |_, _, cx| match cta.action {
                        AppUpdateCtaAction::CheckForUpdate => {
                            update_view.update(cx, |this, cx| this.check_for_update(cx));
                        }
                        AppUpdateCtaAction::OpenUpdateDialog => {
                            update_view.update(cx, |this, cx| {
                                this.open_update_dialog(UpdateDialogMode::Update, cx);
                            });
                        }
                        AppUpdateCtaAction::None => {}
                    }),
                ),
            )
    });

    let conflicts_banner = (!item.active_conflicts.is_empty()).then(|| {
        let count = item.active_conflicts.len();
        let heading = if count == 1 {
            "Conflicts with enabled mod".to_string()
        } else {
            format!("Conflicts with {count} enabled mods")
        };
        let disable_tip = if game_launching {
            Some("Wait for game launch to settle")
        } else if game_locked {
            Some("Wait for active mod operation to finish")
        } else {
            None
        };

        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(p.banner_danger_bg)
            .border_1()
            .border_color(p.banner_danger_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .px(px(14.0))
                    .py(px(9.0))
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .size(px(14.0))
                            .flex_shrink_0()
                            .text_color(p.banner_danger_fg),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.banner_danger_fg)
                            .child(heading),
                    ),
            )
            .children(item.active_conflicts.iter().map(|conflict_id| {
                let resolved = dep_lookup.get(conflict_id);
                let name = resolved.map_or_else(|| conflict_id.clone(), |m| m.name.clone());
                let clickable = resolved.is_some();
                let inspect_view = view.clone();
                let inspect_id = conflict_id.clone();
                let inspect_tip = format!("Inspect {name}");
                let disable_view = view.clone();
                let disable_gid = item.game_id.clone();
                let disable_mid = conflict_id.clone();

                let mut row = h_flex()
                    .id(SharedString::from(format!(
                        "insp-conflict-{}-{}",
                        item.id, conflict_id
                    )))
                    .w_full()
                    .px(px(14.0))
                    .py(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(p.banner_danger_border);

                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .tooltip(move |window, cx| {
                            controls::tooltip(inspect_tip.clone(), window, cx)
                        })
                        .on_click(move |_, _, cx| {
                            let target_id = inspect_id.clone();
                            inspect_view.update(cx, |this, cx| this.select_mod(target_id, cx));
                        });
                }

                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child(name),
                        )
                        .when(clickable, |this| {
                            this.child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(12.0))
                                    .flex_shrink_0()
                                    .text_color(p.faint),
                            )
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "insp-conflict-disable-wrap-{}-{}",
                            item.id, conflict_id
                        )))
                        .flex_shrink_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            controls::button_small(
                                SharedString::from(format!(
                                    "insp-conflict-disable-{}-{}",
                                    item.id, conflict_id
                                )),
                                "Disable",
                                None,
                                Tone::Plain,
                                false,
                                game_locked,
                                &p,
                            )
                            .when_some(disable_tip, |b, tip| {
                                b.tooltip(move |window, cx| controls::tooltip(tip, window, cx))
                            })
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let gid = disable_gid.clone();
                                let mid = disable_mid.clone();
                                disable_view.update(cx, |this, cx| {
                                    this.toggle_mod(gid, mid, false, false, cx);
                                });
                            }),
                        ),
                )
            }))
    });

    let files_card = is_installed.then(|| {
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(p.layer)
            .border_1()
            .border_color(p.stroke)
            .overflow_hidden()
            .child(
                h_flex()
                    .id(SharedString::from(format!("insp-files-toggle-{}", item.id)))
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(press))
                    .on_click(move |_, _, cx| {
                        files_toggle_view.update(cx, |this, cx| {
                            this.toggle_inspector_files(cx);
                        });
                    })
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(theme::LABEL_WEIGHT)
                                    .text_color(p.muted)
                                    .child("Deployed Files"),
                            )
                            .child(mod_list::mono_pill(
                                files.len().to_string(),
                                p.badge_neutral_bg,
                                p.badge_neutral_fg,
                                cx,
                            )),
                    )
                    .child(
                        Icon::new(if files_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(13.0))
                        .text_color(p.faint),
                    ),
            )
            .when(files_open, |this| {
                let body = if files.is_empty() {
                    div()
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(p.stroke)
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .child("No deployed file entries recorded.")
                        .into_any_element()
                } else {
                    v_flex()
                        .children(files.iter().map(|file| {
                            v_flex()
                                .gap(px(4.0))
                                .px(px(14.0))
                                .py(px(8.0))
                                .border_t_1()
                                .border_color(p.stroke)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_start()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_family.clone())
                                                .text_size(px(11.0))
                                                .text_color(p.ink)
                                                .child(file.rel_path.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_family(mono_family.clone())
                                                .font_features(theme::tabular())
                                                .text_size(px(11.0))
                                                .text_color(p.faint)
                                                .child(state::format_bytes(file.size)),
                                        ),
                                )
                                .when(
                                    file.backed_up || file.preserve || file.preserved_on_disable,
                                    |this| {
                                        this.child(
                                            h_flex()
                                                .gap(px(4.0))
                                                .flex_wrap()
                                                .when(file.backed_up, |this| {
                                                    this.child(mod_list::pill(
                                                        "Backup",
                                                        p.badge_neutral_bg,
                                                        p.badge_neutral_fg,
                                                    ))
                                                })
                                                .when(file.preserve, |this| {
                                                    this.child(mod_list::pill(
                                                        "Preserved",
                                                        p.badge_neutral_bg,
                                                        p.badge_neutral_fg,
                                                    ))
                                                })
                                                .when(file.preserved_on_disable, |this| {
                                                    this.child(mod_list::pill(
                                                        "Kept on disable",
                                                        p.badge_warning_bg,
                                                        p.badge_warning_fg,
                                                    ))
                                                }),
                                        )
                                    },
                                )
                        }))
                        .into_any_element()
                };
                this.child(div().opacity(files_t).child(body))
            })
    });

    let maintenance_card = is_installed.then(|| {
        let verify_view = view.clone();
        let repair_view = view.clone();
        let uninstall_view = view;
        let verify_gid = item.game_id.clone();
        let verify_mid = item.id.clone();
        let repair_gid = item.game_id.clone();
        let repair_mid = item.id.clone();
        let uninstall_gid = item.game_id.clone();
        let uninstall_mid = item.id.clone();

        let verify_tip = (!is_verifying)
            .then(|| maint_disabled_tip.clone())
            .flatten();
        let repair_tip = (!is_repairing)
            .then(|| maint_disabled_tip.clone())
            .flatten();
        let uninstall_tip = maint_disabled_tip;

        v_flex()
            .p(px(14.0))
            .gap(px(10.0))
            .rounded(theme::RADIUS_CARD)
            .bg(p.layer)
            .border_1()
            .border_color(p.stroke)
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.muted)
                    .child("Maintenance"),
            )
            .when_some(verify_result, |this, res| {
                let all_ok = res.ok && !res.missing_payload;
                let has_severe =
                    res.missing_payload || !res.missing.is_empty() || !res.corrupted.is_empty();
                let (box_bg, box_border, box_fg, icon) = if all_ok {
                    (
                        p.badge_success_bg,
                        p.stroke,
                        p.badge_success_fg,
                        IconName::CircleCheck,
                    )
                } else if has_severe {
                    (
                        p.banner_danger_bg,
                        p.banner_danger_border,
                        p.banner_danger_fg,
                        IconName::CircleAlert,
                    )
                } else {
                    (
                        p.banner_warning_bg,
                        p.banner_warning_border,
                        p.banner_warning_fg,
                        IconName::TriangleAlert,
                    )
                };

                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .p(px(10.0))
                        .rounded(theme::RADIUS_CARD)
                        .bg(box_bg)
                        .border_1()
                        .border_color(box_border)
                        .opacity(verify_t)
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(Icon::new(icon).size(px(13.0)).text_color(box_fg))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(theme::LABEL_WEIGHT)
                                        .text_color(box_fg)
                                        .child(if all_ok {
                                            "All deployed files verified"
                                        } else {
                                            "Integrity issues detected"
                                        }),
                                ),
                        )
                        .when(res.missing_payload, |this| {
                            this.child(
                                div()
                                    .font_family(mono_family.clone())
                                    .text_size(px(11.0))
                                    .text_color(p.danger)
                                    .child(
                                        "Disabled mod files missing from .rainstaller/disabled/",
                                    ),
                            )
                        })
                        .when(!res.missing.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Missing files",
                                &res.missing,
                                box_fg,
                                &mono_family,
                            ))
                        })
                        .when(!res.corrupted.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Corrupted files",
                                &res.corrupted,
                                box_fg,
                                &mono_family,
                            ))
                        })
                        .when(!res.modified_configs.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Modified configs",
                                &res.modified_configs,
                                if all_ok { p.warning } else { box_fg },
                                &mono_family,
                            ))
                        }),
                )
            })
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(
                        controls::button(
                            SharedString::from(format!("insp-verify-{}", item.id)),
                            "Verify integrity",
                            Some(IconName::ShieldCheck),
                            Tone::Plain,
                            is_verifying,
                            action_disabled && !is_verifying,
                            &p,
                        )
                        .w_full()
                        .justify_start()
                        .when_some(verify_tip, |b, tip| {
                            b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        })
                        .on_click(move |_, _, cx| {
                            let gid = verify_gid.clone();
                            let mid = verify_mid.clone();
                            verify_view.update(cx, |this, cx| {
                                this.verify_mod(gid, mid, cx);
                            });
                        }),
                    )
                    .child(
                        controls::button(
                            SharedString::from(format!("insp-maint-repair-{}", item.id)),
                            "Repair",
                            Some(IconName::Wrench),
                            Tone::Plain,
                            is_repairing,
                            action_disabled && !is_repairing,
                            &p,
                        )
                        .w_full()
                        .justify_start()
                        .when_some(repair_tip, |b, tip| {
                            b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        })
                        .on_click(move |_, _, cx| {
                            let gid = repair_gid.clone();
                            let mid = repair_mid.clone();
                            repair_view.update(cx, |this, cx| {
                                this.repair_mod(gid, mid, cx);
                            });
                        }),
                    )
                    .child(
                        controls::button(
                            SharedString::from(format!("insp-uninstall-{}", item.id)),
                            "Uninstall…",
                            Some(IconName::Trash),
                            Tone::Danger,
                            false,
                            action_disabled,
                            &p,
                        )
                        .w_full()
                        .justify_start()
                        .when_some(uninstall_tip, |b, tip| {
                            b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        })
                        .on_click(move |_, _, cx| {
                            let gid = uninstall_gid.clone();
                            let mid = uninstall_mid.clone();
                            uninstall_view.update(cx, |this, cx| {
                                this.request_uninstall_mod(gid, mid, cx);
                            });
                        }),
                    ),
            )
    });

    let scroll_body = v_flex()
        .id("inspector-scroll")
        .flex_1()
        .min_h_0()
        .px(px(16.0))
        .pb(px(16.0))
        .gap(px(8.0))
        .overflow_y_scrollbar()
        .child(status_card)
        .when_some(app_update_banner, |this, el| this.child(el))
        .when_some(conflicts_banner, |this, el| this.child(el))
        .child(about_card)
        .when_some(deps_card, |this, el| this.child(el))
        .when_some(recommends_card, |this, el| this.child(el))
        .when_some(files_card, |this, el| this.child(el))
        .when_some(maintenance_card, |this, el| this.child(el));

    if overlay {
        let pane_label = SharedString::from(format!("{} details", item.name));
        let pane = v_flex()
            .absolute()
            .top_0()
            .bottom_0()
            .right(INSPECTOR_WIDTH * (progress - 1.0))
            .w(INSPECTOR_WIDTH)
            .min_h_0()
            .bg(p.flyout)
            .border_l_1()
            .border_color(p.stroke_strong)
            .shadow(controls::overlay_inspector_shadow(p.is_dark, progress))
            .when(want_open, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(header)
            .child(scroll_body);
        let pane_el = if want_open {
            pane.id("inspector-overlay-host")
                .role(Role::Dialog)
                .aria_label(pane_label)
                .focus_trap("inspector-overlay-pane", overlay_focus)
                .into_any_element()
        } else {
            pane.id("inspector-overlay-pane").into_any_element()
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("inspector-scrim")
                        .absolute()
                        .inset_0()
                        .bg(p.scrim.opacity(progress))
                        .when(want_open, |d| {
                            d.occlude()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    scrim_view.update(cx, |this, cx| {
                                        this.close_inspector(window, cx);
                                    });
                                })
                        }),
                )
                .child(pane_el)
                .into_any_element(),
        )
    } else {
        Some(
            div()
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .overflow_hidden()
                .w(INSPECTOR_WIDTH * progress)
                .opacity(progress)
                .child(
                    v_flex()
                        .w(INSPECTOR_WIDTH)
                        .flex_shrink_0()
                        .h_full()
                        .min_h_0()
                        .border_l_1()
                        .border_color(p.stroke)
                        .child(header)
                        .child(scroll_body),
                )
                .into_any_element(),
        )
    }
}

fn render_issue_list(
    heading: &str,
    items: &[String],
    heading_color: gpui_kit::Hsla,
    mono_family: &SharedString,
) -> impl IntoElement {
    v_flex()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(theme::LABEL_WEIGHT)
                .text_color(heading_color)
                .child(format!("{heading} ({})", items.len())),
        )
        .children(items.iter().map(|path| {
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_family.clone())
                .text_size(px(11.0))
                .text_color(heading_color)
                .child(path.clone())
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_mode_hysteresis_handles_initial_deadband_and_invalid_widths() {
        assert!(resolve_inspector_overlay_mode(None, 859.9));
        assert!(!resolve_inspector_overlay_mode(None, 860.0));

        assert!(resolve_inspector_overlay_mode(Some(false), 847.9));
        assert!(!resolve_inspector_overlay_mode(Some(false), 848.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), 860.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), 871.9));

        assert!(resolve_inspector_overlay_mode(Some(true), 848.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 860.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 871.9));
        assert!(!resolve_inspector_overlay_mode(Some(true), 872.0));

        assert!(!resolve_inspector_overlay_mode(None, 0.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 0.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), f32::NAN));
        assert!(resolve_inspector_overlay_mode(Some(true), -50.0));
    }

    #[test]
    fn app_update_cta_state_maps_all_update_statuses() {
        use rainstaller_core::{AppUpdateStatus, PendingUpdate, UpdateInfo};

        let info = UpdateInfo {
            current_version: "0.1.6".into(),
            latest_version: "0.2.0".into(),
            has_update: true,
            ..Default::default()
        };
        let pending = PendingUpdate {
            version: "0.2.0".into(),
            sha256: "a".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.2.0.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };

        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Idle),
            AppUpdateCtaState {
                label: "Check for updates",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::UpToDate { checked_at: None }),
            AppUpdateCtaState {
                label: "Check for updates",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Checking),
            AppUpdateCtaState {
                label: "Checking…",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: true,
                disabled: true,
                action: AppUpdateCtaAction::None,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Available(info.clone())),
            AppUpdateCtaState {
                label: "View update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Accent,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 50,
                total: Some(100),
            }),
            AppUpdateCtaState {
                label: "View download",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Ready(pending)),
            AppUpdateCtaState {
                label: "Restart to update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Accent,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Installing),
            AppUpdateCtaState {
                label: "Installing…",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: true,
                disabled: true,
                action: AppUpdateCtaAction::None,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Failed {
                message: "dl failed".into(),
                retryable_info: Some(info),
            }),
            AppUpdateCtaState {
                label: "View update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Failed {
                message: "offline".into(),
                retryable_info: None,
            }),
            AppUpdateCtaState {
                label: "Retry update check",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
    }

    #[test]
    fn overlay_focus_transition_tracks_open_nested_dialog_resize_and_close() {
        // Opening in overlay mode with no modal captures return focus and enters the drawer.
        assert_eq!(
            resolve_overlay_focus_transition(false, true, true, false),
            OverlayFocusTransition::CaptureAndFocusOverlay
        );
        // Opening while a modal dialog is still dismissing defers until the dialog closes.
        assert_eq!(
            resolve_overlay_focus_transition(false, true, true, true),
            OverlayFocusTransition::None
        );
        // Opening a modal dialog on top of an active overlay preserves return focus.
        assert_eq!(
            resolve_overlay_focus_transition(true, true, true, true),
            OverlayFocusTransition::None
        );
        // Staying open in overlay mode is a no-op.
        assert_eq!(
            resolve_overlay_focus_transition(true, true, true, false),
            OverlayFocusTransition::None
        );
        // Closing the overlay drawer restores saved return focus.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, false, false),
            OverlayFocusTransition::RestoreAndClearReturn
        );
        // Resizing wider into side-by-side mode clears return focus without yanking focus out.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, true, false),
            OverlayFocusTransition::ClearReturnOnly
        );
        // Closing while a modal dialog took focus clears return focus without stealing from dialog.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, false, true),
            OverlayFocusTransition::ClearReturnOnly
        );
    }
}
