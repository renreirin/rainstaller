use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window,
    assets::IconName,
    base::transition,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        h_flex,
        progress::Progress,
        scroll::ScrollableElement as _,
        skeleton::Skeleton,
        switch::Switch,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems, uniform_list,
};
use rainstaller_core::ModStatus;

use crate::{
    state::{self, AppModel, MergedModItem, ModFilter, ModOpState, OpsModel},
    theme,
    window::RainstallerWindow,
};

/// Spacious Fluent grouped-card row height.
pub const MOD_ROW_HEIGHT: Pixels = px(84.0);
const SKELETON_ROW_COUNT: usize = 5;

struct RowSnapshot {
    item: MergedModItem,
    op: Option<ModOpState>,
    selected: bool,
    hovered: bool,
    is_last: bool,
}

pub(crate) fn pill(
    label: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded(cx.theme().radius)
        .bg(bg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label.into())
}

pub(crate) fn mono_pill(
    label: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded(cx.theme().radius)
        .bg(bg)
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label.into())
}

pub(crate) fn role_label(role: Option<&str>) -> Option<&'static str> {
    match role.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("framework") => Some("Framework"),
        Some("library") => Some("Library"),
        _ => None,
    }
}

pub(crate) fn role_icon(role: Option<&str>) -> IconName {
    match role.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("framework") => IconName::Blocks,
        Some("library") => IconName::Boxes,
        _ => IconName::Puzzle,
    }
}

pub(crate) fn op_readout(op: &ModOpState) -> String {
    if let Some(progress) = op.progress.as_ref() {
        let pct = op.percent.round().clamp(0.0, 100.0) as u32;
        let speed = state::format_speed(progress.speed_bytes_per_sec);
        let eta = state::format_eta(progress.eta_seconds);
        if speed.is_empty() && eta.is_empty() {
            format!("{pct}%")
        } else if eta.is_empty() {
            format!("{pct}% · {speed}")
        } else {
            format!("{pct}% · {speed} · {eta}")
        }
    } else if !op.message.trim().is_empty() {
        op.message.clone()
    } else {
        state::format_stage(&op.stage)
    }
}

pub(crate) fn is_blocked(item: &MergedModItem) -> bool {
    item.unsupported_strategy || item.requires_app_update || !item.active_conflicts.is_empty()
}

pub(crate) fn render_contextual_action(
    view: Entity<RainstallerWindow>,
    item: &MergedModItem,
    is_busy: bool,
    is_downloading: bool,
    id_prefix: &str,
    primary_cta: bool,
) -> Option<AnyElement> {
    let game_id = item.game_id.clone();
    let mod_id = item.id.clone();

    if is_busy && is_downloading {
        let cancel_view = view;
        return Some(
            Button::new(SharedString::from(format!("{id_prefix}-cancel-{mod_id}")))
                .ghost()
                .label("Cancel")
                .on_click(move |_, _, cx| {
                    let mod_id = mod_id.clone();
                    cancel_view.update(cx, |this, cx| {
                        this.cancel_mod_op(mod_id, cx);
                    });
                })
                .into_any_element(),
        );
    }

    if item.installed.is_none() {
        let install_view = view;
        let btn = Button::new(SharedString::from(format!("{id_prefix}-install-{mod_id}")))
            .label("Install")
            .disabled(is_blocked(item) || is_busy)
            .on_click(move |_, _, cx| {
                let game_id = game_id.clone();
                let mod_id = mod_id.clone();
                install_view.update(cx, |this, cx| {
                    this.install_mod(game_id, mod_id, cx);
                });
            });
        return Some(
            if primary_cta {
                btn.primary()
            } else {
                btn.outline()
            }
            .into_any_element(),
        );
    }

    if item.has_update && !is_blocked(item) {
        let update_view = view;
        let btn = Button::new(SharedString::from(format!("{id_prefix}-update-{mod_id}")))
            .label("Update")
            .disabled(is_busy)
            .on_click(move |_, _, cx| {
                let game_id = game_id.clone();
                let mod_id = mod_id.clone();
                update_view.update(cx, |this, cx| {
                    this.update_mod(game_id, mod_id, cx);
                });
            });
        return Some(
            if primary_cta {
                btn.primary()
            } else {
                btn.outline()
            }
            .into_any_element(),
        );
    }

    if matches!(item.status, ModStatus::Drifted | ModStatus::MissingPayload) {
        let repair_view = view;
        return Some(
            Button::new(SharedString::from(format!("{id_prefix}-repair-{mod_id}")))
                .outline()
                .label("Repair")
                .disabled(is_busy)
                .on_click(move |_, _, cx| {
                    let game_id = game_id.clone();
                    let mod_id = mod_id.clone();
                    repair_view.update(cx, |this, cx| {
                        this.repair_mod(game_id, mod_id, cx);
                    });
                })
                .into_any_element(),
        );
    }

    None
}

pub fn render_mod_list(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    hovered_mod_id: Option<&str>,
    list_scroll: &UniformListScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (
        catalog_loading,
        has_catalog,
        catalog_error,
        offline_error,
        filter,
        search_query,
        all_count,
        rows,
    ) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let active_game_id = app.active_game().map(|g| g.id.as_str());
        let all_count = active_game_id
            .map(|gid| app.counts_for_game(gid).all)
            .unwrap_or(0);
        let filtered = active_game_id
            .map(|gid| app.filtered_mods(gid))
            .unwrap_or_default();
        let selected_id = if app.inspector_open {
            app.selected_mod_id.as_deref()
        } else {
            None
        };
        let total = filtered.len();
        let rows: Arc<Vec<RowSnapshot>> = Arc::new(
            filtered
                .into_iter()
                .enumerate()
                .map(|(ix, item)| {
                    let op = ops.op_for_game(&item.game_id, &item.id).cloned();
                    let selected = selected_id == Some(item.id.as_str());
                    let hovered = hovered_mod_id == Some(item.id.as_str());
                    RowSnapshot {
                        item,
                        op,
                        selected,
                        hovered,
                        is_last: ix + 1 == total,
                    }
                })
                .collect(),
        );
        (
            app.catalog_loading,
            app.catalog.is_some(),
            app.catalog_error.clone(),
            app.offline_error.clone(),
            app.filter,
            app.search_query.clone(),
            all_count,
            rows,
        )
    };

    let is_empty_or_offline =
        (!has_catalog && !catalog_loading) || (has_catalog && (all_count == 0 || rows.is_empty()));
    let empty_t = transition(
        ("mod-list-empty", "fade"),
        if is_empty_or_offline {
            1.0_f32
        } else {
            0.0_f32
        },
        theme::fast_transition(cx),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let radius = cx.theme().radius;

    let inner = if catalog_loading && !has_catalog {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .children((0..SKELETON_ROW_COUNT).map(|ix| {
                h_flex()
                    .w_full()
                    .h(MOD_ROW_HEIGHT)
                    .px_5()
                    .py_3p5()
                    .gap_4()
                    .items_center()
                    .justify_between()
                    .relative()
                    .when(ix + 1 < SKELETON_ROW_COUNT, |this| {
                        this.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(76.0))
                                .right(px(20.0))
                                .h(px(1.0))
                                .bg(palette.divider),
                        )
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_4()
                            .items_center()
                            .child(
                                Skeleton::new()
                                    .w(px(40.0))
                                    .h(px(40.0))
                                    .rounded(theme::RADIUS_PILL)
                                    .flex_shrink_0(),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .child(
                                        Skeleton::new()
                                            .h_3p5()
                                            .w(px(if ix % 2 == 0 { 180.0 } else { 220.0 }))
                                            .rounded(radius),
                                    )
                                    .child(
                                        Skeleton::new()
                                            .h_3()
                                            .w(px(if ix % 2 == 0 { 300.0 } else { 240.0 }))
                                            .rounded(radius)
                                            .secondary(),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                Skeleton::new()
                                    .h_3()
                                    .w(px(48.0))
                                    .rounded(radius)
                                    .secondary(),
                            )
                            .child(Skeleton::new().h_7().w(px(64.0)).rounded(radius)),
                    )
            }))
            .into_any_element()
    } else if !has_catalog && !catalog_loading {
        let error_msg = catalog_error.or(offline_error);
        let retry_view = view.clone();
        let settings_view = view;
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_3()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(
                h_flex()
                    .w(px(48.0))
                    .h(px(48.0))
                    .rounded(theme::RADIUS_CARD)
                    .bg(palette.surface_subtle)
                    .border_1()
                    .border_color(palette.divider)
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::WifiOff)
                            .size(px(22.0))
                            .text_color(muted_fg),
                    ),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child("Catalog unavailable"),
            )
            .when_some(error_msg, |this, err| {
                this.child(
                    div()
                        .max_w(px(420.0))
                        .text_center()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(err),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("retry-catalog")
                            .primary()
                            .icon(IconName::RefreshCw)
                            .label("Retry")
                            .loading(catalog_loading)
                            .on_click(move |_, _, cx| {
                                retry_view.update(cx, |this, cx| {
                                    this.refresh_catalog(true, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("offline-catalog-settings")
                            .outline()
                            .icon(IconName::Settings)
                            .label("Catalog settings")
                            .on_click(move |_, _, cx| {
                                settings_view.update(cx, |this, cx| {
                                    this.open_settings(cx);
                                });
                            }),
                    ),
            )
            .into_any_element()
    } else if all_count == 0 {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_2p5()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(
                h_flex()
                    .w(px(48.0))
                    .h(px(48.0))
                    .rounded(theme::RADIUS_CARD)
                    .bg(palette.surface_subtle)
                    .border_1()
                    .border_color(palette.divider)
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::Package)
                            .size(px(22.0))
                            .text_color(muted_fg),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted_fg)
                    .child("No mods listed for this game yet."),
            )
            .into_any_element()
    } else if rows.is_empty() {
        let query_empty = search_query.trim().is_empty();
        let show_up_to_date = filter == ModFilter::Updates && query_empty;
        let show_none_installed = filter == ModFilter::Installed && query_empty;
        let clear_view = view;
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_3()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(
                h_flex()
                    .w(px(48.0))
                    .h(px(48.0))
                    .rounded(theme::RADIUS_CARD)
                    .bg(palette.surface_subtle)
                    .border_1()
                    .border_color(palette.divider)
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(if show_up_to_date {
                            IconName::CircleCheck
                        } else if show_none_installed {
                            IconName::Package
                        } else {
                            IconName::Search
                        })
                        .size(px(22.0))
                        .text_color(if show_up_to_date {
                            palette.badge_success_fg
                        } else {
                            muted_fg
                        }),
                    ),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(if show_up_to_date {
                        "All mods are up to date"
                    } else if show_none_installed {
                        "No mods installed yet"
                    } else {
                        "No mods match your filter"
                    }),
            )
            .when(!show_up_to_date, |this| {
                this.child(
                    Button::new("clear-filters")
                        .outline()
                        .label(if show_none_installed {
                            "Browse all mods"
                        } else {
                            "Clear filters"
                        })
                        .on_click(move |_, window, cx| {
                            clear_view.update(cx, |this, cx| {
                                this.clear_filters(window, cx);
                            });
                        }),
                )
            })
            .into_any_element()
    } else {
        let count = rows.len();
        let list_rows = Arc::clone(&rows);
        let list_view = view;

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .child(
                uniform_list("mod-list", count, move |range, window, cx| {
                    range
                        .filter_map(|ix| {
                            let snap = list_rows.get(ix)?;
                            Some(
                                render_mod_row(list_view.clone(), snap, window, cx)
                                    .into_any_element(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(list_scroll)
                .size_full(),
            )
            .vertical_scrollbar(list_scroll)
            .into_any_element()
    };

    // Single elevated rounded card wrapping the mod list & empty/loading states.
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .px_7()
        .pb_6()
        .flex()
        .flex_col()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .size_full()
                .rounded(theme::RADIUS_CARD)
                .border_1()
                .border_color(palette.card_border)
                .bg(palette.surface_card)
                .overflow_hidden()
                .child(inner),
        )
}

fn render_mod_row(
    view: Entity<RainstallerWindow>,
    snap: &RowSnapshot,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let palette = theme::shell_palette(cx);
    let fast = theme::fast_transition(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let primary = cx.theme().primary;
    let mono_family = cx.theme().mono_font_family.clone();
    let transparent = Hsla::transparent_black();

    let item = &snap.item;
    let op = snap.op.as_ref();
    let is_busy = op.is_some();
    let has_progress = op.is_some_and(|op| op.progress.is_some());
    let is_downloading =
        has_progress || op.is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();

    let sel_t = transition(
        (SharedString::from(format!("row-sel-{}", item.id)), "sel"),
        if snap.selected { 1.0_f32 } else { 0.0_f32 },
        fast.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let hov_t = transition(
        (SharedString::from(format!("row-hov-{}", item.id)), "hov"),
        if snap.hovered && !snap.selected {
            1.0_f32
        } else {
            0.0_f32
        },
        fast.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let prog_op = transition(
        (SharedString::from(format!("row-prog-op-{}", item.id)), "op"),
        if op.is_some() { 1.0_f32 } else { 0.0_f32 },
        fast,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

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

    let (line2_text, line2_mono, line2_color) = if let Some(op) = op {
        (op_readout(op), true, primary)
    } else if item.unlisted {
        (
            "Removed from catalog · installed locally".to_string(),
            false,
            muted_fg,
        )
    } else {
        (item.summary.clone(), false, muted_fg)
    };

    let meta_text = if is_installed {
        state::format_version(item.installed_version.as_deref().unwrap_or(&item.version))
    } else if let Some(size) = item.download_size {
        state::format_bytes(size)
    } else {
        state::format_version(&item.version)
    };

    let row_view = view.clone();
    let hover_view = view.clone();
    let hover_mod_id = item.id.clone();
    let row_mod_id = item.id.clone();
    let action_btn =
        render_contextual_action(view.clone(), item, is_busy, is_downloading, "row", false);
    let switch_game_id = item.game_id.clone();
    let switch_mod_id = item.id.clone();
    let switch_view = view;
    let row_bg = if sel_t >= hov_t && sel_t > 0.001 {
        Hsla {
            a: palette.row_selected_bg.a * sel_t,
            ..palette.row_selected_bg
        }
    } else if hov_t > 0.001 {
        Hsla {
            a: palette.row_hover_bg.a * hov_t,
            ..palette.row_hover_bg
        }
    } else {
        transparent
    };
    let row_border = if sel_t > 0.001 {
        Hsla {
            a: palette.row_selected_border.a * sel_t,
            ..palette.row_selected_border
        }
    } else {
        transparent
    };

    let row = h_flex()
        .id(SharedString::from(format!("mod-row-{}", item.id)))
        .w_full()
        .h(MOD_ROW_HEIGHT)
        .px_5()
        .py_3p5()
        .gap_4()
        .items_center()
        .justify_between()
        .relative()
        .border_1()
        .border_color(row_border)
        .bg(row_bg)
        .cursor_pointer()
        .on_hover(move |is_hovered, _, cx| {
            let hovered = *is_hovered;
            let mod_id = hover_mod_id.clone();
            hover_view.update(cx, |this, cx| {
                if hovered {
                    this.set_hovered_mod(Some(mod_id), None, cx);
                } else {
                    this.set_hovered_mod(None, Some(&mod_id), cx);
                }
            });
        })
        .on_click(move |_, _, cx| {
            let mod_id = row_mod_id.clone();
            row_view.update(cx, |this, cx| {
                this.select_mod(mod_id, cx);
            });
        })
        .when(!snap.is_last && sel_t < 0.99, |this| {
            this.child(
                div()
                    .absolute()
                    .bottom(px(-1.0))
                    .left(px(76.0))
                    .right(px(20.0))
                    .h(px(1.0))
                    .bg(palette.divider)
                    .opacity(1.0 - sel_t),
            )
        });

    row.child(
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_4()
            .items_center()
            .child(
                h_flex()
                    .w(px(40.0))
                    .h(px(40.0))
                    .flex_shrink_0()
                    .rounded(theme::RADIUS_PILL)
                    .bg(tile_bg)
                    .border_1()
                    .border_color(tile_border)
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(role_icon(item.role.as_deref()))
                            .size(px(18.0))
                            .text_color(tile_fg),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(rems(0.95))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(item.name.clone()),
                            )
                            .when_some(role_label(item.role.as_deref()), |this, label| {
                                this.child(pill(
                                    label,
                                    palette.badge_neutral_bg,
                                    palette.badge_neutral_fg,
                                    cx,
                                ))
                            })
                            .when(is_installed && item.has_update, |this| {
                                let from = state::format_version(
                                    item.installed_version.as_deref().unwrap_or(""),
                                );
                                let to = state::format_version(&item.version);
                                this.child(mono_pill(
                                    format!("Update {from} → {to}"),
                                    palette.badge_warning_bg,
                                    palette.badge_warning_fg,
                                    cx,
                                ))
                            })
                            .when(is_installed && item.status == ModStatus::Drifted, |this| {
                                this.child(pill(
                                    "Drifted",
                                    palette.badge_warning_bg,
                                    palette.badge_warning_fg,
                                    cx,
                                ))
                            })
                            .when(
                                is_installed && item.status == ModStatus::MissingPayload,
                                |this| {
                                    this.child(pill(
                                        "Missing files",
                                        palette.badge_danger_bg,
                                        palette.badge_danger_fg,
                                        cx,
                                    ))
                                },
                            )
                            .when(item.unlisted, |this| {
                                this.child(pill(
                                    "Unlisted",
                                    palette.badge_warning_bg,
                                    palette.badge_warning_fg,
                                    cx,
                                ))
                            })
                            .when(item.unsupported_strategy, |this| {
                                this.child(pill(
                                    "Unsupported",
                                    palette.badge_warning_bg,
                                    palette.badge_warning_fg,
                                    cx,
                                ))
                            })
                            .when(item.requires_app_update, |this| {
                                this.child(pill(
                                    "Update app",
                                    palette.badge_warning_bg,
                                    palette.badge_warning_fg,
                                    cx,
                                ))
                            })
                            .when(!item.active_conflicts.is_empty(), |this| {
                                this.child(pill(
                                    "Conflicts",
                                    palette.badge_danger_bg,
                                    palette.badge_danger_fg,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(rems(0.84))
                            .text_color(line2_color)
                            .when(line2_mono, |this| this.font_family(mono_family.clone()))
                            .child(line2_text),
                    ),
            ),
    )
    .child(
        h_flex()
            .gap_3()
            .items_center()
            .flex_shrink_0()
            .child(
                div()
                    .font_family(mono_family)
                    .text_size(rems(0.82))
                    .text_color(muted_fg)
                    .child(meta_text),
            )
            .when(action_btn.is_some() || is_installed, |this| {
                this.child(
                    h_flex()
                        .id(SharedString::from(format!("mod-controls-{}", item.id)))
                        .gap_3()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .when_some(action_btn, |this, btn| this.child(btn))
                        .when(is_installed, |this| {
                            this.child(
                                Switch::new(SharedString::from(format!("sw-{}", item.id)))
                                    .checked(item.enabled)
                                    .color(primary)
                                    .disabled(is_busy || (is_blocked(item) && !item.enabled))
                                    .accessibility_label(format!("Toggle {}", item.name))
                                    .on_change(move |checked, _, cx| {
                                        let game_id = switch_game_id.clone();
                                        let mod_id = switch_mod_id.clone();
                                        let enable = *checked;
                                        switch_view.update(cx, |this, cx| {
                                            this.toggle_mod(game_id, mod_id, enable, false, cx);
                                        });
                                    }),
                            )
                        }),
                )
            })
            .child(
                Icon::new(IconName::ChevronRight)
                    .small()
                    .text_color(muted_fg),
            ),
    )
    .when_some(op, |this, op| {
        this.child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .opacity(prog_op)
                .child(
                    Progress::new(SharedString::from(format!("mod-prog-{}", item.id)))
                        .with_size(Size::Size(px(3.0)))
                        .color(primary)
                        .value(op.percent as f32)
                        .loading(!has_progress),
                ),
        )
    })
}
