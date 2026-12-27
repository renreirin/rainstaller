use std::collections::HashMap;

use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Presence, transition},
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        h_flex,
        progress::Progress,
        scroll::ScrollableElement as _,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::ModStatus;

use crate::{
    mod_list,
    state::{self, AppModel, MergedModItem, OpsModel},
    theme,
    window::RainstallerWindow,
};

pub const INSPECTOR_WIDTH: Pixels = px(400.0);

pub fn render_inspector(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    files_open: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement + use<>> {
    let want_open = {
        let app = app_entity.read(cx);
        app.inspector_open && app.selected_mod().is_some()
    };
    let presence = Presence::new("mod-inspector", want_open)
        .transition(theme::normal_transition(cx))
        .sample(window, cx);
    if !presence.should_render() {
        return None;
    }
    let progress = presence.progress.clamp(0.0, 1.0);

    let (item, op, dep_lookup, verify_result) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let item = app.selected_mod()?;
        let op = ops.op_for_game(&item.game_id, &item.id).cloned();
        let dep_lookup: HashMap<String, MergedModItem> = if item.requires.is_empty()
            && item.recommends.is_empty()
            && item.active_conflicts.is_empty()
        {
            HashMap::new()
        } else {
            app.merged_mods(&item.game_id)
                .into_iter()
                .map(|m| (m.id.clone(), m))
                .collect()
        };
        let verify_result = app.verify_result(&item.game_id, &item.id).cloned();
        (item, op, dep_lookup, verify_result)
    };
    let op = op.as_ref();
    let verify_result = verify_result.as_ref();
    let fast = theme::fast_transition(cx);
    let prog_op = transition(
        (
            SharedString::from(format!("insp-prog-op-{}", item.id)),
            "op",
        ),
        if op.is_some() { 1.0_f32 } else { 0.0_f32 },
        fast.clone(),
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
        fast.clone(),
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
        fast,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let primary = cx.theme().primary;
    let warning = palette.badge_warning_fg;
    let danger = palette.badge_danger_fg;
    let mono_family = cx.theme().mono_font_family.clone();
    let hover_bg = palette.row_hover_bg;

    let is_busy = op.is_some();
    let is_verifying = op.is_some_and(|op| op.stage.eq_ignore_ascii_case("verifying"));
    let is_repairing = op.is_some_and(|op| op.stage.eq_ignore_ascii_case("repairing"));
    let has_progress = op.is_some_and(|op| op.progress.is_some());
    let is_downloading =
        has_progress || op.is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();

    let (tile_bg, tile_border, tile_fg) = match item.status {
        ModStatus::MissingPayload if is_installed => (
            palette.badge_danger_bg,
            palette.banner_danger_border,
            palette.badge_danger_fg,
        ),
        ModStatus::Drifted if is_installed => (
            palette.banner_warning_bg,
            palette.banner_warning_border,
            palette.badge_warning_fg,
        ),
        _ if item.enabled => (palette.accent_soft_bg, palette.active_nav_border, primary),
        _ => (palette.surface_subtle, palette.divider, muted_fg),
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

    let close_view = view.clone();
    let switch_view = view.clone();
    let switch_gid = item.game_id.clone();
    let switch_mid = item.id.clone();
    let action_btn = mod_list::render_contextual_action(
        view.clone(),
        &item,
        is_busy,
        is_downloading,
        "insp",
        true,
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
        .px_5()
        .py_5()
        .gap_3()
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .items_start()
                        .child(
                            h_flex()
                                .w(px(42.0))
                                .h(px(42.0))
                                .flex_shrink_0()
                                .rounded(theme::RADIUS_PILL)
                                .bg(tile_bg)
                                .border_1()
                                .border_color(tile_border)
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(mod_list::role_icon(item.role.as_deref()))
                                        .size(px(20.0))
                                        .text_color(tile_fg),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(item.name.clone()),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .flex_wrap()
                                        .when_some(
                                            item.author.as_deref().filter(|a| !a.trim().is_empty()),
                                            |this, author| {
                                                this.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .child(author.to_string()),
                                                )
                                            },
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_family.clone())
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .child(version_line),
                                        ),
                                ),
                        ),
                )
                .child(
                    Button::new("close-inspector")
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .tooltip("Close inspector (Esc)")
                        .on_click(move |_, _, cx| {
                            close_view.update(cx, |this, cx| {
                                this.close_inspector(cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .when_some(mod_list::role_label(item.role.as_deref()), |this, label| {
                    this.child(mod_list::pill(
                        label,
                        palette.badge_neutral_bg,
                        palette.badge_neutral_fg,
                        cx,
                    ))
                })
                .when(is_installed && item.status == ModStatus::Ok, |this| {
                    if item.enabled {
                        this.child(mod_list::pill(
                            "Enabled",
                            palette.badge_success_bg,
                            palette.badge_success_fg,
                            cx,
                        ))
                    } else {
                        this.child(mod_list::pill(
                            "Disabled",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                            cx,
                        ))
                    }
                })
                .when(is_installed && item.status == ModStatus::Drifted, |this| {
                    this.child(mod_list::pill(
                        "Drifted",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(
                    is_installed && item.status == ModStatus::MissingPayload,
                    |this| {
                        this.child(mod_list::pill(
                            "Missing files",
                            palette.badge_danger_bg,
                            palette.badge_danger_fg,
                            cx,
                        ))
                    },
                )
                .when(item.unlisted, |this| {
                    this.child(mod_list::pill(
                        "Unlisted",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(item.unsupported_strategy, |this| {
                    this.child(mod_list::pill(
                        "Unsupported",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(item.requires_app_update, |this| {
                    let label = match item.min_app_version.as_deref() {
                        Some(v) if !v.is_empty() => format!("Requires v{v}"),
                        _ => "Update app".into(),
                    };
                    this.child(mod_list::pill(
                        label,
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(!item.active_conflicts.is_empty(), |this| {
                    this.child(mod_list::pill(
                        "Conflicts",
                        palette.badge_danger_bg,
                        palette.badge_danger_fg,
                        cx,
                    ))
                }),
        );

    let status_card = v_flex()
        .p_4()
        .gap_3()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(if is_installed {
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .child(
                            Switch::new(SharedString::from(format!("insp-sw-{}", item.id)))
                                .checked(item.enabled)
                                .color(primary)
                                .disabled(is_busy || (mod_list::is_blocked(&item) && !item.enabled))
                                .accessibility_label(format!("Toggle {}", item.name))
                                .on_change(move |checked, _, cx| {
                                    let gid = switch_gid.clone();
                                    let mid = switch_mid.clone();
                                    let enable = *checked;
                                    switch_view.update(cx, |this, cx| {
                                        this.toggle_mod(gid, mid, enable, false, cx);
                                    });
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(if item.enabled { "Enabled" } else { "Disabled" }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .child("Not installed")
                        .into_any_element()
                })
                .when_some(action_btn, |this, btn| this.child(btn)),
        )
        .when_some(op, |this, op| {
            this.child(
                v_flex()
                    .gap_1p5()
                    .opacity(prog_op)
                    .child(
                        Progress::new(SharedString::from(format!("insp-prog-{}", item.id)))
                            .with_size(Size::XSmall)
                            .color(primary)
                            .value(op.percent as f32)
                            .loading(!has_progress),
                    )
                    .child(
                        div()
                            .font_family(mono_family.clone())
                            .text_xs()
                            .text_color(primary)
                            .child(mod_list::op_readout(op)),
                    ),
            )
        });

    let about_card = v_flex()
        .p_4()
        .gap_2p5()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child("About"),
        )
        .child(div().text_sm().text_color(fg).child(about_text))
        .when(!item.tags.is_empty(), |this| {
            this.child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(item.tags.iter().map(|tag| {
                        mod_list::pill(
                            tag.clone(),
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                            cx,
                        )
                    })),
            )
        });

    let deps_card = (!item.requires.is_empty()).then(|| {
        let dep_count = item.requires.len();
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(palette.surface_card)
            .border_1()
            .border_color(palette.card_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(palette.divider)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("Dependencies"),
                    )
                    .child(mod_list::mono_pill(
                        dep_count.to_string(),
                        palette.badge_neutral_bg,
                        palette.badge_neutral_fg,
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
                            palette.badge_success_bg,
                            palette.badge_success_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) if m.installed.is_some() => (
                            m.name.clone(),
                            "Disabled",
                            palette.badge_warning_bg,
                            palette.badge_warning_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) => (
                            m.name.clone(),
                            "Not installed",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        None => (
                            dep_id.clone(),
                            "Not in catalog",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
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
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .when(ix > 0, |this| {
                        this.border_t_1().border_color(palette.divider)
                    });

                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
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
                        .gap_3()
                        .items_center()
                        .child(
                            h_flex()
                                .w(px(30.0))
                                .h(px(30.0))
                                .flex_shrink_0()
                                .rounded(cx.theme().radius)
                                .bg(palette.surface_subtle)
                                .items_center()
                                .justify_center()
                                .child(Icon::new(dep_icon).small().text_color(muted_fg)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(dep_name),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_shrink_0()
                        .child(mod_list::pill(dep_status, status_bg, status_fg, cx))
                        .when(clickable, |this| {
                            this.child(
                                Icon::new(IconName::ChevronRight)
                                    .small()
                                    .text_color(muted_fg),
                            )
                        }),
                )
            }))
    });

    let recommends_card = (!item.recommends.is_empty()).then(|| {
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(palette.surface_card)
            .border_1()
            .border_color(palette.card_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .px_4()
                    .py_2p5()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(palette.divider)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_fg)
                            .child("Recommended"),
                    )
                    .child(mod_list::mono_pill(
                        item.recommends.len().to_string(),
                        palette.badge_neutral_bg,
                        palette.badge_neutral_fg,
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
                            palette.badge_success_bg,
                            palette.badge_success_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) if m.installed.is_some() => (
                            m.name.clone(),
                            "Disabled",
                            palette.badge_warning_bg,
                            palette.badge_warning_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        Some(m) => (
                            m.name.clone(),
                            "Not installed",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                            mod_list::role_icon(m.role.as_deref()),
                            true,
                        ),
                        None => (
                            rec_id.clone(),
                            "Not in catalog",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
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
                    .px_4()
                    .py_3()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .when(ix > 0, |this| {
                        this.border_t_1().border_color(palette.divider)
                    });
                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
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
                        .gap_3()
                        .items_center()
                        .child(
                            h_flex()
                                .w(px(30.0))
                                .h(px(30.0))
                                .flex_shrink_0()
                                .rounded(cx.theme().radius)
                                .bg(palette.surface_subtle)
                                .items_center()
                                .justify_center()
                                .child(Icon::new(rec_icon).small().text_color(muted_fg)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(rec_name),
                        ),
                )
                .child(mod_list::pill(rec_status, status_bg, status_fg, cx))
            }))
    });

    let conflicts_banner = (!item.active_conflicts.is_empty()).then(|| {
        let names = item
            .active_conflicts
            .iter()
            .map(|id| dep_lookup.get(id).map_or(id.as_str(), |m| m.name.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        div()
            .px_4()
            .py_3()
            .rounded(theme::RADIUS_BANNER)
            .bg(palette.badge_danger_bg)
            .text_sm()
            .text_color(palette.badge_danger_fg)
            .child(format!(
                "Conflicts with enabled mod(s): {names}. Disable them first."
            ))
    });

    let files_card = is_installed.then(|| {
        v_flex()
            .rounded(theme::RADIUS_CARD)
            .bg(palette.surface_card)
            .border_1()
            .border_color(palette.card_border)
            .overflow_hidden()
            .child(
                h_flex()
                    .id(SharedString::from(format!("insp-files-toggle-{}", item.id)))
                    .w_full()
                    .px_4()
                    .py_3()
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .on_click(move |_, _, cx| {
                        files_toggle_view.update(cx, |this, cx| {
                            this.toggle_inspector_files(cx);
                        });
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted_fg)
                                    .child("Deployed Files"),
                            )
                            .child(mod_list::mono_pill(
                                files.len().to_string(),
                                palette.badge_neutral_bg,
                                palette.badge_neutral_fg,
                                cx,
                            )),
                    )
                    .child(
                        Icon::new(if files_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small()
                        .text_color(muted_fg),
                    ),
            )
            .when(files_open, |this| {
                let body = if files.is_empty() {
                    div()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(palette.divider)
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No deployed file entries recorded.")
                        .into_any_element()
                } else {
                    v_flex()
                        .children(files.iter().map(|file| {
                            v_flex()
                                .gap_1()
                                .px_4()
                                .py_2()
                                .border_t_1()
                                .border_color(palette.divider)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_start()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_family.clone())
                                                .text_xs()
                                                .text_color(fg)
                                                .child(file.rel_path.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_family(mono_family.clone())
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .child(state::format_bytes(file.size)),
                                        ),
                                )
                                .when(
                                    file.backed_up || file.preserve || file.preserved_on_disable,
                                    |this| {
                                        this.child(
                                            h_flex()
                                                .gap_1()
                                                .flex_wrap()
                                                .when(file.backed_up, |this| {
                                                    this.child(mod_list::pill(
                                                        "Backup",
                                                        palette.badge_neutral_bg,
                                                        palette.badge_neutral_fg,
                                                        cx,
                                                    ))
                                                })
                                                .when(file.preserve, |this| {
                                                    this.child(mod_list::pill(
                                                        "Preserved",
                                                        palette.badge_neutral_bg,
                                                        palette.badge_neutral_fg,
                                                        cx,
                                                    ))
                                                })
                                                .when(file.preserved_on_disable, |this| {
                                                    this.child(mod_list::pill(
                                                        "Kept on disable",
                                                        palette.badge_warning_bg,
                                                        palette.badge_warning_fg,
                                                        cx,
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

        v_flex()
            .p_4()
            .gap_2p5()
            .rounded(theme::RADIUS_CARD)
            .bg(palette.surface_card)
            .border_1()
            .border_color(palette.card_border)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_fg)
                    .child("Maintenance"),
            )
            .when_some(verify_result, |this, res| {
                let all_ok = res.ok && !res.missing_payload;
                let has_severe =
                    res.missing_payload || !res.missing.is_empty() || !res.corrupted.is_empty();
                let (box_bg, box_border, box_fg, icon) = if all_ok {
                    (
                        palette.badge_success_bg,
                        palette.divider,
                        palette.badge_success_fg,
                        IconName::CircleCheck,
                    )
                } else if has_severe {
                    (
                        palette.banner_danger_bg,
                        palette.banner_danger_border,
                        palette.banner_danger_fg,
                        IconName::CircleAlert,
                    )
                } else {
                    (
                        palette.banner_warning_bg,
                        palette.banner_warning_border,
                        palette.banner_warning_fg,
                        IconName::TriangleAlert,
                    )
                };

                this.child(
                    v_flex()
                        .gap_1p5()
                        .p_3()
                        .rounded(theme::RADIUS_BANNER)
                        .bg(box_bg)
                        .border_1()
                        .border_color(box_border)
                        .opacity(verify_t)
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(Icon::new(icon).xsmall().text_color(box_fg))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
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
                                    .text_xs()
                                    .text_color(danger)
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
                                if all_ok { warning } else { box_fg },
                                &mono_family,
                            ))
                        }),
                )
            })
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        Button::new(SharedString::from(format!("insp-verify-{}", item.id)))
                            .outline()
                            .w_full()
                            .justify_start()
                            .icon(IconName::ShieldCheck)
                            .label("Verify integrity")
                            .loading(is_verifying)
                            .disabled(is_busy)
                            .on_click(move |_, _, cx| {
                                let gid = verify_gid.clone();
                                let mid = verify_mid.clone();
                                verify_view.update(cx, |this, cx| {
                                    this.verify_mod(gid, mid, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("insp-maint-repair-{}", item.id)))
                            .outline()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Wrench)
                            .label("Repair")
                            .loading(is_repairing)
                            .disabled(is_busy)
                            .on_click(move |_, _, cx| {
                                let gid = repair_gid.clone();
                                let mid = repair_mid.clone();
                                repair_view.update(cx, |this, cx| {
                                    this.repair_mod(gid, mid, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("insp-uninstall-{}", item.id)))
                            .danger()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Trash)
                            .label("Uninstall…")
                            .disabled(is_busy)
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
                    .border_color(palette.divider)
                    .child(header)
                    .child(
                        v_flex()
                            .id("inspector-scroll")
                            .flex_1()
                            .min_h_0()
                            .px_5()
                            .pb_6()
                            .gap_3p5()
                            .overflow_y_scrollbar()
                            .child(status_card)
                            .when_some(conflicts_banner, |this, el| this.child(el))
                            .child(about_card)
                            .when_some(deps_card, |this, el| this.child(el))
                            .when_some(recommends_card, |this, el| this.child(el))
                            .when_some(files_card, |this, el| this.child(el))
                            .when_some(maintenance_card, |this, el| this.child(el)),
                    ),
            ),
    )
}

fn render_issue_list(
    heading: &str,
    items: &[String],
    heading_color: gpui_kit::Hsla,
    mono_family: &SharedString,
) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(heading_color)
                .child(format!("{heading} ({})", items.len())),
        )
        .children(items.iter().map(|path| {
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_family.clone())
                .text_xs()
                .text_color(heading_color)
                .child(path.clone())
        }))
}
