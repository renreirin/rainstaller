use std::collections::HashMap;

use gpui_kit::{
    App, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    component::{Icon, Sizable as _, Size, h_flex, progress::Progress, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus, VerifyResult};

use crate::{
    controls::{self, Tone},
    mod_list,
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

pub(super) fn render_deps_card(ctx: &CardContext<'_>, cx: &App) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let hover = p.hover;
    let press = p.press;

    (!item.requires.is_empty()).then(|| {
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
                let resolved = ctx.dep_lookup.get(dep_id);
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
                let dep_view = ctx.view.clone();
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
    })
}

pub(super) fn render_recommends_card(ctx: &CardContext<'_>, cx: &App) -> Option<impl IntoElement> {
    let item = ctx.item;
    let p = ctx.p;
    let hover = p.hover;
    let press = p.press;

    (!item.recommends.is_empty()).then(|| {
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
                let resolved = ctx.dep_lookup.get(rec_id);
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
                let rec_view = ctx.view.clone();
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
    })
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
                    controls::button_small(
                        SharedString::from(format!("insp-app-update-cta-{}", item.id)),
                        cta.label,
                        Some(cta.icon),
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
                                ctx.game_locked,
                                p,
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
    let is_installed = item.installed.is_some();
    let files = item
        .installed
        .as_ref()
        .map(|i| i.files.as_slice())
        .unwrap_or(&[]);
    let files_toggle_view = ctx.view.clone();

    is_installed.then(|| {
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
                        controls::button(
                            SharedString::from(format!("insp-verify-{}", item.id)),
                            "Verify integrity",
                            Some(IconName::ShieldCheck),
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
                        controls::button(
                            SharedString::from(format!("insp-maint-repair-{}", item.id)),
                            "Repair",
                            Some(IconName::Wrench),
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
                        controls::button(
                            SharedString::from(format!("insp-uninstall-{}", item.id)),
                            "Uninstall…",
                            Some(IconName::Trash),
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
