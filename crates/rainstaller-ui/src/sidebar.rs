use std::sync::Arc;

use gpui_kit::{
    App, Entity, FontFeatures, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::transition,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        badge::Badge,
        button::{Button, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, rems,
};
use rainstaller_core::APP_VERSION;

use crate::{
    state::{AppModel, OpsModel, WorkspaceView},
    theme,
    window::RainstallerWindow,
};

const SIDEBAR_WIDTH: f32 = 248.0;
const SIDEBAR_COLLAPSED_WIDTH: f32 = 60.0;

struct SidebarGameRow {
    id: String,
    name: String,
    installed: usize,
    updates: usize,
    is_active: bool,
}

pub fn render_sidebar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (collapsed, catalog_loading, settings_active, rows, active_count, active_pct) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let active_game_id = app.active_game().map(|g| g.id.as_str());
        let rows: Vec<SidebarGameRow> = app
            .games()
            .iter()
            .map(|game| {
                let counts = app.counts_for_game(&game.id);
                let is_active = app.active_view == WorkspaceView::Game
                    && active_game_id == Some(game.id.as_str());
                SidebarGameRow {
                    id: game.id.clone(),
                    name: game.name.clone(),
                    installed: counts.installed,
                    updates: counts.updates,
                    is_active,
                }
            })
            .collect();
        let (active_count, active_pct) = ops.active_summary();
        (
            app.sidebar_collapsed,
            app.catalog_loading,
            app.active_view == WorkspaceView::Settings,
            rows,
            active_count,
            active_pct,
        )
    };

    let palette = theme::shell_palette(cx);
    let fast = theme::fast_transition(cx);
    let width = if collapsed {
        px(SIDEBAR_COLLAPSED_WIDTH)
    } else {
        px(SIDEBAR_WIDTH)
    };
    let mono_family = cx.theme().mono_font_family.clone();
    let muted_fg = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let primary = cx.theme().primary;
    let warning = palette.badge_warning_fg;
    let hover_bg = palette.row_hover_bg;
    let active_nav_bg = palette.active_nav_bg;

    let toggle_view = view.clone();
    let settings_view = view.clone();

    let game_items: Vec<_> = rows
        .into_iter()
        .map(|game| {
            let game_id = game.id;
            let game_name = game.name;
            let has_updates = game.updates > 0;
            let tip_name = if has_updates {
                let noun = if game.updates == 1 {
                    "update"
                } else {
                    "updates"
                };
                format!("{game_name} · {} {noun}", game.updates)
            } else {
                game_name.clone()
            };
            let is_active = game.is_active;
            let nav_view = view.clone();
            let active_t = transition(
                (SharedString::from(format!("nav-active-{game_id}")), "pill"),
                if is_active { 1.0_f32 } else { 0.0_f32 },
                fast.clone(),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            let nav_bg = Hsla {
                a: active_nav_bg.a * active_t,
                ..active_nav_bg
            };

            h_flex()
                .id(SharedString::from(format!("nav-game-{game_id}")))
                .relative()
                .w_full()
                .h_10()
                .px_3()
                .gap_3()
                .items_center()
                .when(collapsed, |this| {
                    this.justify_center()
                        .tooltip(move |window, cx| Tooltip::new(tip_name.clone()).build(window, cx))
                })
                .when(!collapsed, |this| this.justify_between())
                .rounded(theme::RADIUS_PILL)
                .bg(nav_bg)
                .cursor_pointer()
                .when(!is_active, |this| {
                    this.hover(move |style| style.bg(hover_bg).text_color(fg))
                })
                .when(active_t > 0.01, |this| {
                    this.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(3.0))
                                    .h(px(18.0 * active_t))
                                    .rounded_full()
                                    .bg(primary)
                                    .opacity(active_t),
                            ),
                    )
                })
                .on_click(move |_, _, cx| {
                    let game_id = game_id.clone();
                    nav_view.update(cx, |this, cx| {
                        this.select_game(game_id, cx);
                    });
                })
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .when(!collapsed, |this| this.flex_1().min_w_0())
                        .child(
                            Icon::new(IconName::Gamepad2)
                                .size(px(18.0))
                                .text_color(if is_active { fg } else { muted_fg }),
                        )
                        .when(collapsed && has_updates, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top_2()
                                    .right_2()
                                    .size_1p5()
                                    .rounded_full()
                                    .bg(warning),
                            )
                        })
                        .when(!collapsed, |this| {
                            this.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(rems(0.92))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if is_active { fg } else { muted_fg })
                                    .child(game_name),
                            )
                        }),
                )
                .when(
                    !collapsed && (game.installed > 0 || game.updates > 0),
                    |this| {
                        this.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_shrink_0()
                                .when(game.installed > 0, |this| {
                                    this.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(theme::RADIUS_PILL)
                                            .bg(palette.surface_subtle)
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .font_features(FontFeatures(Arc::new(vec![(
                                                "tnum".into(),
                                                1,
                                            )])))
                                            .child(game.installed.to_string()),
                                    )
                                })
                                .when(game.updates > 0, |this| {
                                    let badge_el = Badge::new()
                                        .count(game.updates)
                                        .color(warning)
                                        .child(if game.updates > 99 {
                                            div().w_5().h_3()
                                        } else if game.updates >= 10 {
                                            div().w_4().h_3()
                                        } else {
                                            div().w_3p5().h_3()
                                        });
                                    let wrap = div().flex_shrink_0();
                                    let wrap = if game.updates > 99 {
                                        wrap.mr_2()
                                    } else if game.updates >= 10 {
                                        wrap.mr_1p5()
                                    } else {
                                        wrap.mr_0p5()
                                    };
                                    this.child(wrap.child(badge_el))
                                }),
                        )
                    },
                )
        })
        .collect();

    let settings_t = transition(
        ("nav-active-settings", "pill"),
        if settings_active { 1.0_f32 } else { 0.0_f32 },
        fast.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let active_ops_t = transition(
        ("sidebar-active-ops", "fade"),
        if active_count > 0 { 1.0_f32 } else { 0.0_f32 },
        fast,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let settings_bg = Hsla {
        a: active_nav_bg.a * settings_t,
        ..active_nav_bg
    };

    let no_games = game_items.is_empty();

    v_flex()
        .w(width)
        .flex_shrink_0()
        .h_full()
        .px_3()
        .py_3p5()
        .justify_between()
        .gap_3p5()
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .gap_2p5()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .when(collapsed, |this| this.justify_center())
                        .when(!collapsed, |this| this.justify_between().px_1p5())
                        .child(
                            Button::new("toggle-sidebar")
                                .ghost()
                                .icon(IconName::PanelLeft)
                                .tooltip("Toggle sidebar (Ctrl+B)")
                                .on_click(move |_, _, cx| {
                                    toggle_view.update(cx, |this, cx| {
                                        this.toggle_sidebar(cx);
                                    });
                                }),
                        )
                        .when(!collapsed, |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted_fg)
                                    .child("Games"),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_1p5()
                        .overflow_hidden()
                        .when(no_games && !collapsed, |this| {
                            this.child(div().px_2p5().py_2().text_xs().text_color(muted_fg).child(
                                if catalog_loading {
                                    "Loading games…"
                                } else {
                                    "No games in catalog"
                                },
                            ))
                        })
                        .children(game_items),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .when(active_count > 0, |this| {
                    let pct_label =
                        active_pct.map(|pct| format!("{}%", pct.round().clamp(0.0, 100.0) as u32));
                    let tip = match &pct_label {
                        Some(pct) => format!("{active_count} active ({pct})"),
                        None => format!("{active_count} active"),
                    };
                    this.child(
                        h_flex()
                            .id("sidebar-active-ops")
                            .w_full()
                            .items_center()
                            .when(collapsed, |this| {
                                this.justify_center().px_1().tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                            })
                            .when(!collapsed, |this| this.justify_between().px_3())
                            .py_2()
                            .gap_2()
                            .rounded(theme::RADIUS_PILL)
                            .bg(palette.accent_soft_bg)
                            .border_1()
                            .border_color(palette.active_nav_border)
                            .opacity(active_ops_t)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        Icon::new(IconName::ArrowDownToLine)
                                            .small()
                                            .text_color(primary),
                                    )
                                    .when(!collapsed, |this| {
                                        this.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .child(format!("{active_count} active")),
                                        )
                                    }),
                            )
                            .when(!collapsed, |this| {
                                this.when_some(pct_label, |this, pct| {
                                    this.child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(mono_family.clone())
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(pct),
                                    )
                                })
                            }),
                    )
                })
                .child(
                    v_flex()
                        .pt_2()
                        .gap_1p5()
                        .border_t_1()
                        .border_color(palette.divider)
                        .child(
                            h_flex()
                                .id("nav-settings")
                                .relative()
                                .w_full()
                                .h_10()
                                .px_3()
                                .gap_3()
                                .items_center()
                                .when(collapsed, |this| {
                                    this.justify_center().tooltip(|window, cx| {
                                        Tooltip::new("Settings (Ctrl+,)").build(window, cx)
                                    })
                                })
                                .rounded(theme::RADIUS_PILL)
                                .bg(settings_bg)
                                .cursor_pointer()
                                .when(!settings_active, |this| {
                                    this.hover(move |style| style.bg(hover_bg))
                                })
                                .when(settings_t > 0.01, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .w(px(3.0))
                                                    .h(px(18.0 * settings_t))
                                                    .rounded_full()
                                                    .bg(primary)
                                                    .opacity(settings_t),
                                            ),
                                    )
                                })
                                .on_click(move |_, _, cx| {
                                    settings_view.update(cx, |this, cx| {
                                        this.open_settings(cx);
                                    });
                                })
                                .child(
                                    Icon::new(IconName::Settings)
                                        .size(px(18.0))
                                        .text_color(if settings_active { fg } else { muted_fg }),
                                )
                                .when(!collapsed, |this| {
                                    this.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(rems(0.92))
                                            .font_weight(if settings_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if settings_active { fg } else { muted_fg })
                                            .child("Settings"),
                                    )
                                }),
                        )
                        .when(!collapsed, |this| {
                            this.child(
                                div()
                                    .px_3()
                                    .font_family(mono_family)
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(format!("v{APP_VERSION}")),
                            )
                        }),
                ),
        )
}
