use std::{collections::HashMap, path::Path};

use gpui_kit::{
    App, BoxShadow, Entity, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, MotionReveal},
    component::{Icon, Sizable as _, Size, h_flex, progress::Progress, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus, VerifyResult};

use crate::{
    controls::{self, Tone},
    mod_list, motion,
    state::{self, MergedModItem, ModOpState, UpdateDialogMode},
    theme,
    window::RainstallerWindow,
};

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

pub(super) struct CardContext<'a> {
    pub view: &'a Entity<RainstallerWindow>,
    pub item: &'a MergedModItem,
    pub op: Option<&'a ModOpState>,
    pub game_dir: Option<&'a Path>,
    pub dep_lookup: &'a HashMap<String, MergedModItem>,
    pub conflict_names: &'a [String],
    pub game_locked: bool,
    pub game_launching: bool,
    pub p: &'a theme::ShellPalette,
    pub mono_family: &'a SharedString,
}

pub(super) fn render_status_card(
    ctx: &CardContext<'_>,
    prog_op: f32,
    switch_disabled: bool,
    switch_tip: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let item = ctx.item;
    let p = ctx.p;
    let is_busy = ctx.op.is_some();
    let has_progress = ctx.op.is_some_and(|op| op.progress.is_some());
    let is_downloading = has_progress
        || ctx
            .op
            .is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();

    let switch_view = ctx.view.clone();
    let switch_gid = item.game_id.clone();
    let switch_mid = item.id.clone();
    let action_btn = mod_list::render_contextual_action(
        ctx.view.clone(),
        item,
        is_busy,
        is_downloading,
        ctx.game_locked,
        ctx.game_launching,
        ctx.conflict_names,
        "insp",
        true,
        p,
    );

    v_flex()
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
        .when_some(ctx.op, |this, op| {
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
                            .font_family(ctx.mono_family.clone())
                            .font_features(theme::tabular())
                            .text_size(px(11.0))
                            .text_color(p.accent)
                            .child(mod_list::op_readout(op)),
                    ),
            )
        })
}

pub(super) fn render_about_card(ctx: &CardContext<'_>) -> impl IntoElement {
    let item = ctx.item;
    let p = ctx.p;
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

    v_flex()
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
        })
}

/// Inset 2px Fluent 2 focus ring so edge-to-edge rows inside `overflow_hidden()` cards aren't clipped.
fn inset_focus_ring(color: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(2.0),
        inset: true,
    }]
}

pub(super) fn files_toggle_aria_label(file_count: usize, expanded: bool) -> String {
    let verb = if expanded { "Collapse" } else { "Expand" };
    let noun = if file_count == 1 { "file" } else { "files" };
    format!("{verb} deployed files ({file_count} {noun})")
}

fn render_related_mods_card(
    ctx: &CardContext<'_>,
    heading: &'static str,
    id_prefix: &'static str,
    ids: &[String],
    cx: &App,
) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let hover = p.hover;
    let press = p.press;
    let accent = p.accent;

    (!ids.is_empty()).then(|| {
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
                            .child(heading),
                    )
                    .child(mod_list::mono_pill(
                        ids.len().to_string(),
                        p.badge_neutral_bg,
                        p.badge_neutral_fg,
                        cx,
                    )),
            )
            .children(ids.iter().enumerate().map(|(ix, related_id)| {
                let resolved = ctx.dep_lookup.get(related_id);
                let (related_name, related_status, status_bg, status_fg, related_icon, clickable) =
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
                            related_id.clone(),
                            "Not in catalog",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                            IconName::Puzzle,
                            false,
                        ),
                    };
                let row_id = SharedString::from(format!("{id_prefix}-{}-{related_id}", item.id));
                let aria = format!("Inspect {related_name}, {related_status}");
                let left = h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        Icon::new(related_icon)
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
                            .child(related_name),
                    );
                let right = h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .flex_shrink_0()
                    .child(mod_list::pill(related_status, status_bg, status_fg))
                    .when(clickable, |this| {
                        this.child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(13.0))
                                .text_color(p.faint),
                        )
                    });

                if clickable {
                    let target_view = ctx.view.clone();
                    let target_id = related_id.clone();
                    BaseButton::new(row_id)
                        .accessibility_label(aria)
                        .w_full()
                        .px(px(14.0))
                        .py(px(10.0))
                        .gap(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .line_height(relative(4.0 / 3.0))
                        .when(ix > 0, |this| this.border_t_1().border_color(p.stroke))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .focus_visible(move |s| s.shadow(inset_focus_ring(accent)))
                        .on_click(move |_, _, cx| {
                            let target_id = target_id.clone();
                            target_view.update(cx, |this, cx| {
                                this.select_mod(target_id, cx);
                            });
                        })
                        .child(left)
                        .child(right)
                        .into_any_element()
                } else {
                    h_flex()
                        .id(row_id)
                        .w_full()
                        .px(px(14.0))
                        .py(px(10.0))
                        .gap(px(10.0))
                        .items_center()
                        .justify_between()
                        .when(ix > 0, |this| this.border_t_1().border_color(p.stroke))
                        .child(left)
                        .child(right)
                        .into_any_element()
                }
            }))
    })
}

pub(super) fn render_deps_card(ctx: &CardContext<'_>, cx: &App) -> Option<impl IntoElement> {
    render_related_mods_card(ctx, "Dependencies", "insp-dep", &ctx.item.requires, cx)
}

pub(super) fn render_recommends_card(ctx: &CardContext<'_>, cx: &App) -> Option<impl IntoElement> {
    render_related_mods_card(ctx, "Recommended", "insp-rec", &ctx.item.recommends, cx)
}

pub(super) fn render_app_update_banner(
    ctx: &CardContext<'_>,
    app_update_status: &AppUpdateStatus,
) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;

    item.requires_app_update.then(|| {
        let cta = app_update_cta_state(app_update_status);
        let update_view = ctx.view.clone();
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
                    controls::button_small_motion(
                        SharedString::from(format!("insp-app-update-cta-{}", item.id)),
                        cta.label,
                        Some(cta.icon),
                        SharedString::from(format!("insp-app-update-cta-{}", item.id)),
                        cta.tone,
                        cta.loading,
                        cta.disabled,
                        p,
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
    })
}

pub(super) fn render_conflicts_banner(ctx: &CardContext<'_>) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let hover = p.hover;
    let press = p.press;
    let accent = p.accent;

    (!item.active_conflicts.is_empty()).then(|| {
        let count = item.active_conflicts.len();
        let heading = if count == 1 {
            "Conflicts with enabled mod".to_string()
        } else {
            format!("Conflicts with {count} enabled mods")
        };
        let disable_tip = if ctx.game_launching {
            Some("Wait for game launch to settle")
        } else if ctx.game_locked {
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
                let resolved = ctx.dep_lookup.get(conflict_id);
                let name = resolved.map_or_else(|| conflict_id.clone(), |m| m.name.clone());
                let clickable = resolved.is_some();
                let inspect_view = ctx.view.clone();
                let inspect_id = conflict_id.clone();
                let inspect_tip = format!("Inspect {name}");
                let disable_view = ctx.view.clone();
                let disable_gid = item.game_id.clone();
                let disable_mid = conflict_id.clone();
                let inspect_row_id =
                    SharedString::from(format!("insp-conflict-{}-{}", item.id, conflict_id));
                let name_el = div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.ink)
                    .child(name);

                let inspect_el = if clickable {
                    BaseButton::new(inspect_row_id)
                        .accessibility_label(inspect_tip.clone())
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .line_height(relative(4.0 / 3.0))
                        .rounded(theme::RADIUS_CONTROL)
                        .px(px(6.0))
                        .py(px(4.0))
                        .ml(px(-6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(press))
                        .focus_visible(move |s| s.shadow(inset_focus_ring(accent)))
                        .tooltip(move |window, cx| {
                            controls::tooltip(inspect_tip.clone(), window, cx)
                        })
                        .on_click(move |_, _, cx| {
                            let target_id = inspect_id.clone();
                            inspect_view.update(cx, |this, cx| this.select_mod(target_id, cx));
                        })
                        .child(name_el)
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(p.faint),
                        )
                        .into_any_element()
                } else {
                    h_flex()
                        .id(inspect_row_id)
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .items_center()
                        .child(name_el)
                        .into_any_element()
                };

                let disable_btn = controls::button_small(
                    SharedString::from(format!(
                        "insp-conflict-disable-{}-{}",
                        item.id, conflict_id
                    )),
                    "Disable",
                    None,
                    Tone::Plain,
                    false,
                    ctx.game_locked,
                    p,
                )
                .flex_shrink_0()
                .when_some(disable_tip, |b, tip| {
                    b.tooltip(move |window, cx| controls::tooltip(tip, window, cx))
                })
                .on_click(move |_, _, cx| {
                    let gid = disable_gid.clone();
                    let mid = disable_mid.clone();
                    disable_view.update(cx, |this, cx| {
                        this.toggle_mod(gid, mid, false, false, cx);
                    });
                });

                h_flex()
                    .w_full()
                    .px(px(14.0))
                    .py(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(p.banner_danger_border)
                    .child(inspect_el)
                    .child(disable_btn)
            }))
    })
}

pub(super) fn render_files_card(
    ctx: &CardContext<'_>,
    files_open: bool,
    files_t: f32,
    cx: &App,
) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let hover = p.hover;
    let press = p.press;
    let accent = p.accent;
    let is_installed = item.installed.is_some();
    let files = item
        .installed
        .as_ref()
        .map(|i| i.files.as_slice())
        .unwrap_or(&[]);
    let files_toggle_view = ctx.view.clone();

    is_installed.then(|| {
        let files_motion_key = SharedString::from(format!("insp-files-chevron-{}", item.id));
        let files_chevron_icon = if files_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(p.layer)
            .border_1()
            .border_color(p.stroke)
            .overflow_hidden()
            .child(
                BaseButton::new(SharedString::from(format!("insp-files-toggle-{}", item.id)))
                    .relative()
                    .accessibility_label(files_toggle_aria_label(files.len(), files_open))
                    .aria_expanded(files_open)
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .flex()
                    .justify_between()
                    .items_center()
                    .line_height(relative(4.0 / 3.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(press))
                    .focus_visible(move |s| s.shadow(inset_focus_ring(accent)))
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
                    .child(div().flex_shrink_0().text_color(p.faint).child(
                        motion::icon::MovingIcon::new(
                            files_motion_key.clone(),
                            files_chevron_icon,
                            px(13.0),
                        ),
                    ))
                    .child(motion::icon::icon_probe(files_motion_key)),
            )
            .child({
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
                        .children(files.iter().enumerate().map(|(ix, file)| {
                            let show_badges =
                                file.backed_up || file.preserve || file.preserved_on_disable;
                            let show_config_actions = ctx.game_dir.is_some()
                                && file.preserve
                                && (item.enabled || file.preserved_on_disable);
                            let can_open_config = show_config_actions
                                && rainstaller_core::is_safe_config_extension(&file.rel_path);
                            let game_dir_for_open = ctx.game_dir.map(Path::to_path_buf);
                            let game_dir_for_reveal = ctx.game_dir.map(Path::to_path_buf);
                            let open_view = ctx.view.clone();
                            let reveal_view = ctx.view.clone();
                            let open_rel = file.rel_path.clone();
                            let reveal_rel = file.rel_path.clone();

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
                                                .font_family(ctx.mono_family.clone())
                                                .text_size(px(11.0))
                                                .text_color(p.ink)
                                                .child(file.rel_path.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_family(ctx.mono_family.clone())
                                                .font_features(theme::tabular())
                                                .text_size(px(11.0))
                                                .text_color(p.faint)
                                                .child(state::format_bytes(file.size)),
                                        ),
                                )
                                .when(show_badges || show_config_actions, |this| {
                                    this.child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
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
                                            .when(show_config_actions, |this| {
                                                let open_label =
                                                    format!("Open {}", file.rel_path);
                                                let reveal_label = format!(
                                                    "Show {} in Explorer",
                                                    file.rel_path
                                                );
                                                this.child(
                                                    h_flex()
                                                        .flex_shrink_0()
                                                        .gap(px(2.0))
                                                        .items_center()
                                                        .when(can_open_config, |this| {
                                                            let dir = game_dir_for_open.clone();
                                                            let rel = open_rel.clone();
                                                            let v = open_view.clone();
                                                            this.child(
                                                                BaseButton::new(
                                                                    SharedString::from(format!(
                                                                        "insp-file-open-{}-{ix}",
                                                                        item.id
                                                                    )),
                                                                )
                                                                .relative()
                                                                .w(px(22.0))
                                                                .h(px(22.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .rounded(theme::RADIUS_CONTROL)
                                                                .cursor_pointer()
                                                                .hover(move |s| s.bg(hover))
                                                                .active(move |s| s.bg(press))
                                                                .focus_visible(move |s| {
                                                                    s.shadow(inset_focus_ring(
                                                                        accent,
                                                                    ))
                                                                })
                                                                .accessibility_label(open_label)
                                                                .tooltip(|window, cx| {
                                                                    controls::tooltip(
                                                                        "Open config file",
                                                                        window,
                                                                        cx,
                                                                    )
                                                                })
                                                                .on_click(move |_, _, cx| {
                                                                    if let Some(dir) = dir.clone() {
                                                                        let rel = rel.clone();
                                                                        v.update(cx, |this, cx| {
                                                                            this.open_mod_config_file(
                                                                                dir, rel, cx,
                                                                            );
                                                                        });
                                                                    }
                                                                })
                                                                .child(
                                                                    Icon::new(
                                                                        IconName::ExternalLink,
                                                                    )
                                                                    .size(px(12.0))
                                                                    .text_color(p.muted),
                                                                ),
                                                            )
                                                        })
                                                        .child(
                                                            BaseButton::new(SharedString::from(
                                                                format!(
                                                                    "insp-file-reveal-{}-{ix}",
                                                                    item.id
                                                                ),
                                                            ))
                                                            .relative()
                                                            .w(px(22.0))
                                                            .h(px(22.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded(theme::RADIUS_CONTROL)
                                                            .cursor_pointer()
                                                            .hover(move |s| s.bg(hover))
                                                            .active(move |s| s.bg(press))
                                                            .focus_visible(move |s| {
                                                                s.shadow(inset_focus_ring(accent))
                                                            })
                                                            .accessibility_label(reveal_label)
                                                            .tooltip(|window, cx| {
                                                                controls::tooltip(
                                                                    "Show in Explorer",
                                                                    window,
                                                                    cx,
                                                                )
                                                            })
                                                            .on_click(move |_, _, cx| {
                                                                if let Some(dir) =
                                                                    game_dir_for_reveal.clone()
                                                                {
                                                                    let rel = reveal_rel.clone();
                                                                    reveal_view.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.reveal_mod_file(
                                                                                dir, rel, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                            })
                                                            .child(
                                                                Icon::new(IconName::FolderOpen)
                                                                    .size(px(12.0))
                                                                    .text_color(p.muted),
                                                            ),
                                                        ),
                                                )
                                            }),
                                    )
                                })
                        }))
                        .into_any_element()
                };
                MotionReveal::new(
                    SharedString::from(format!("insp-files-reveal-{}", item.id)),
                    files_t,
                    div().opacity(files_t).child(body).into_any_element(),
                )
            })
    })
}

pub(super) fn render_maintenance_card(
    ctx: &CardContext<'_>,
    verify_result: Option<&VerifyResult>,
    verify_t: f32,
    action_disabled: bool,
    maint_disabled_tip: Option<String>,
) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let is_installed = item.installed.is_some();
    let is_verifying = ctx
        .op
        .is_some_and(|op| op.stage.eq_ignore_ascii_case("verifying"));
    let is_repairing = ctx
        .op
        .is_some_and(|op| op.stage.eq_ignore_ascii_case("repairing"));

    is_installed.then(|| {
        let verify_view = ctx.view.clone();
        let repair_view = ctx.view.clone();
        let uninstall_view = ctx.view.clone();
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
                                    .font_family(ctx.mono_family.clone())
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
                                ctx.mono_family,
                            ))
                        })
                        .when(!res.corrupted.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Corrupted files",
                                &res.corrupted,
                                box_fg,
                                ctx.mono_family,
                            ))
                        })
                        .when(!res.modified_configs.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Modified configs",
                                &res.modified_configs,
                                if all_ok { p.warning } else { box_fg },
                                ctx.mono_family,
                            ))
                        }),
                )
            })
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(
                        controls::button_motion(
                            SharedString::from(format!("insp-verify-{}", item.id)),
                            "Verify integrity",
                            Some(IconName::ShieldCheck),
                            SharedString::from(format!("insp-verify-{}", item.id)),
                            Tone::Plain,
                            is_verifying,
                            action_disabled && !is_verifying,
                            p,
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
                        controls::button_motion(
                            SharedString::from(format!("insp-maint-repair-{}", item.id)),
                            "Repair",
                            Some(IconName::Wrench),
                            SharedString::from(format!("insp-repair-{}", item.id)),
                            Tone::Plain,
                            is_repairing,
                            action_disabled && !is_repairing,
                            p,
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
                        controls::button_motion(
                            SharedString::from(format!("insp-uninstall-{}", item.id)),
                            "Uninstall…",
                            Some(IconName::Trash),
                            SharedString::from(format!("insp-uninstall-{}", item.id)),
                            Tone::Danger,
                            false,
                            action_disabled,
                            p,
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
    })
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
