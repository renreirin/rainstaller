use std::sync::Arc;

use gpui_kit::{
    App, Entity, FontFeatures, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        badge::Badge,
        button::{Button, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::FluentBuilder as _, px,
};
use rainstaller_core::APP_VERSION;

use crate::{
    state::{AppModel, OpsModel, WorkspaceView},
    theme,
    window::RainstallerWindow,
};

const SIDEBAR_WIDTH: f32 = 228.0;
const SIDEBAR_COLLAPSED_WIDTH: f32 = 52.0;

pub fn render_sidebar(
    view: Entity<RainstallerWindow>,
    app: &AppModel,
    ops: &OpsModel,
    cx: &App,
) -> impl IntoElement {
    let palette = theme::shell_palette(cx);
    let collapsed = app.sidebar_collapsed;
    let width = if collapsed {
        px(SIDEBAR_COLLAPSED_WIDTH)
    } else {
        px(SIDEBAR_WIDTH)
    };
    let games = app.games();
    let active_game_id = app.active_game().map(|g| g.id.as_str());
    let (active_count, active_pct) = ops.active_summary();
    let settings_active = app.active_view == WorkspaceView::Settings;
    let mono_family = cx.theme().mono_font_family.clone();
    let muted_fg = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let primary = cx.theme().primary;
    let warning = palette.badge_warning_fg;
    let hover_bg = palette.row_hover_bg;
    let active_nav_bg = palette.active_nav_bg;
    let transparent = Hsla::transparent_black();

    let toggle_view = view.clone();
    let settings_view = view.clone();

    v_flex()
        .w(width)
        .flex_shrink_0()
        .h_full()
        .bg(palette.chrome_bg)
        .px_2p5()
        .py_3()
        .justify_between()
        .gap_3()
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
                                .small()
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
                        .gap_1()
                        .overflow_hidden()
                        .when(games.is_empty() && !collapsed, |this| {
                            this.child(
                                div().px_2p5().py_2().text_xs().text_color(muted_fg).child(
                                    if app.catalog_loading {
                                        "Loading games…"
                                    } else {
                                        "No games in catalog"
                                    },
                                ),
                            )
                        })
                        .children(games.iter().map(|game| {
                            let is_active = app.active_view == WorkspaceView::Game
                                && active_game_id == Some(game.id.as_str());
                            let game_id = game.id.clone();
                            let game_name = game.name.clone();
                            let tip_name = game_name.clone();
                            let counts = app.counts_for_game(&game.id);
                            let nav_view = view.clone();
                            let nav_bg = if is_active { active_nav_bg } else { transparent };

                            h_flex()
                                .id(SharedString::from(format!("nav-game-{game_id}")))
                                .relative()
                                .w_full()
                                .h_9()
                                .px_3()
                                .gap_2p5()
                                .items_center()
                                .when(collapsed, |this| {
                                    this.justify_center().tooltip(move |window, cx| {
                                        Tooltip::new(tip_name.clone()).build(window, cx)
                                    })
                                })
                                .when(!collapsed, |this| this.justify_between())
                                .rounded(theme::RADIUS_PILL)
                                .bg(nav_bg)
                                .cursor_pointer()
                                .when(!is_active, |this| {
                                    this.hover(move |style| style.bg(hover_bg).text_color(fg))
                                })
                                .when(is_active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_2()
                                            .bottom_2()
                                            .w(px(3.0))
                                            .rounded_full()
                                            .bg(primary),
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
                                        .gap_2p5()
                                        .items_center()
                                        .when(!collapsed, |this| this.flex_1().min_w_0())
                                        .child(
                                            Icon::new(IconName::Gamepad2).small().text_color(
                                                if is_active { primary } else { muted_fg },
                                            ),
                                        )
                                        .when(!collapsed, |this| {
                                            this.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_base()
                                                    .font_weight(if is_active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(if is_active {
                                                        fg
                                                    } else {
                                                        muted_fg
                                                    })
                                                    .child(game_name),
                                            )
                                        }),
                                )
                                .when(
                                    !collapsed && (counts.installed > 0 || counts.updates > 0),
                                    |this| {
                                        this.child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .flex_shrink_0()
                                                .when(counts.installed > 0, |this| {
                                                    this.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(theme::RADIUS_PILL)
                                                            .bg(palette.surface_subtle)
                                                            .text_xs()
                                                            .text_color(muted_fg)
                                                            .font_features(FontFeatures(Arc::new(
                                                                vec![("tnum".into(), 1)],
                                                            )))
                                                            .child(counts.installed.to_string()),
                                                    )
                                                })
                                                .when(counts.updates > 0, |this| {
                                                    let badge_el = Badge::new()
                                                        .count(counts.updates)
                                                        .color(warning)
                                                        .child(if counts.updates > 99 {
                                                            div().w_5().h_3()
                                                        } else if counts.updates >= 10 {
                                                            div().w_4().h_3()
                                                        } else {
                                                            div().w_3p5().h_3()
                                                        });
                                                    let wrap = div().flex_shrink_0();
                                                    let wrap = if counts.updates > 99 {
                                                        wrap.mr_2()
                                                    } else if counts.updates >= 10 {
                                                        wrap.mr_1p5()
                                                    } else {
                                                        wrap.mr_0p5()
                                                    };
                                                    this.child(wrap.child(badge_el))
                                                }),
                                        )
                                    },
                                )
                        })),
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
                            .when(!collapsed, |this| this.justify_between().px_2p5())
                            .py_1p5()
                            .gap_1p5()
                            .rounded(theme::RADIUS_PILL)
                            .bg(palette.accent_soft_bg)
                            .border_1()
                            .border_color(palette.active_nav_border)
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        Icon::new(IconName::ArrowDownToLine)
                                            .xsmall()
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
                                .h_9()
                                .px_3()
                                .gap_2p5()
                                .items_center()
                                .when(collapsed, |this| {
                                    this.justify_center().tooltip(|window, cx| {
                                        Tooltip::new("Settings (Ctrl+,)").build(window, cx)
                                    })
                                })
                                .rounded(theme::RADIUS_PILL)
                                .bg(if settings_active {
                                    active_nav_bg
                                } else {
                                    transparent
                                })
                                .cursor_pointer()
                                .when(!settings_active, |this| {
                                    this.hover(move |style| style.bg(hover_bg))
                                })
                                .when(settings_active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_2()
                                            .bottom_2()
                                            .w(px(3.0))
                                            .rounded_full()
                                            .bg(primary),
                                    )
                                })
                                .on_click(move |_, _, cx| {
                                    settings_view.update(cx, |this, cx| {
                                        this.open_settings(cx);
                                    });
                                })
                                .child(Icon::new(IconName::Settings).small().text_color(
                                    if settings_active { primary } else { muted_fg },
                                ))
                                .when(!collapsed, |this| {
                                    this.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_base()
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
                                    .px_2p5()
                                    .font_family(mono_family)
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child(format!("v{APP_VERSION}")),
                            )
                        }),
                ),
        )
}
