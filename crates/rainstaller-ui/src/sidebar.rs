use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::{
    App, Bounds, BoxShadow, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, ElementExt as _, motion::transition},
    canvas,
    component::{ActiveTheme as _, Icon, h_flex, scroll::ScrollableElement as _, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::APP_VERSION;

use crate::{
    controls::{self, StateTone},
    state::{AppModel, GameCounts, OpsModel, WorkspaceView},
    theme,
    window::RainstallerWindow,
};

const SIDEBAR_WIDTH: f32 = 228.0;
const SIDEBAR_COLLAPSED_WIDTH: f32 = 52.0;
const NAV_INSET: f32 = 8.0;
const NAV_SPACING: f32 = 10.0;
const GEOM_EPS: f32 = 0.5;

pub(crate) fn sidebar_count_badge(counts: GameCounts) -> Option<usize> {
    (counts.enabled > 0).then_some(counts.enabled)
}

pub(crate) fn sidebar_toggle_aria_label(collapsed: bool) -> &'static str {
    if collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    }
}

struct SidebarGameRow {
    id: String,
    name: String,
    enabled_badge: Option<usize>,
    updates: usize,
    is_active: bool,
}

#[derive(Default)]
struct NavGeom {
    container_top: Option<Pixels>,
    games_viewport: Option<Bounds<Pixels>>,
    items: HashMap<SharedString, Bounds<Pixels>>,
}

impl NavGeom {
    fn record_container(&mut self, top: Pixels) -> bool {
        let changed = self
            .container_top
            .is_none_or(|old| f32::from(old - top).abs() > GEOM_EPS);
        if changed {
            self.container_top = Some(top);
        }
        changed
    }

    fn record_games_viewport(&mut self, bounds: Bounds<Pixels>) -> bool {
        let changed = self.games_viewport.is_none_or(|old| {
            f32::from(old.top() - bounds.top()).abs() > GEOM_EPS
                || f32::from(old.size.height - bounds.size.height).abs() > GEOM_EPS
        });
        if changed {
            self.games_viewport = Some(bounds);
        }
        changed
    }

    fn record_item(&mut self, key: SharedString, bounds: Bounds<Pixels>) -> bool {
        let changed = self.items.get(&key).is_none_or(|old| {
            f32::from(old.top() - bounds.top()).abs() > GEOM_EPS
                || f32::from(old.size.height - bounds.size.height).abs() > GEOM_EPS
        });
        if changed {
            self.items.insert(key, bounds);
        }
        changed
    }

    fn marker_top(&self, key: &str) -> Option<f32> {
        let container_top = self.container_top?;
        let item = self.items.get(key)?;
        if key.starts_with("game:")
            && let Some(vp) = self.games_viewport
            && (item.top() < vp.top() - px(1.0) || item.bottom() > vp.bottom() + px(1.0))
        {
            return None;
        }
        Some(f32::from(item.center().y - container_top) - 8.0)
    }
}

pub fn render_sidebar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (collapsed, catalog_loading, home_active, settings_active, rows, active_count, active_pct) = {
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
                    enabled_badge: sidebar_count_badge(counts),
                    updates: counts.updates,
                    is_active,
                }
            })
            .collect();
        let (active_count, active_pct) = ops.active_summary();
        (
            app.sidebar_collapsed,
            app.catalog_loading,
            app.active_view == WorkspaceView::Home,
            app.active_view == WorkspaceView::Settings,
            rows,
            active_count,
            active_pct,
        )
    };

    let p = theme::shell_palette(cx);
    let slow = theme::transition_slow();
    let width = transition(
        ("sidebar-width", "w"),
        if collapsed {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            SIDEBAR_WIDTH
        },
        slow.clone(),
        window,
        cx,
    );
    let reveal = ((width - SIDEBAR_COLLAPSED_WIDTH) / (SIDEBAR_WIDTH - SIDEBAR_COLLAPSED_WIDTH))
        .clamp(0.0, 1.0);
    let show_labels = reveal > 0.12;
    let mono_family = cx.theme().mono_font_family.clone();

    let geom = window
        .use_keyed_state("sidebar-nav-geom", cx, |_, _| {
            Rc::new(RefCell::new(NavGeom::default()))
        })
        .read(cx)
        .clone();

    let active_key: Option<SharedString> = if home_active {
        Some("home".into())
    } else if settings_active {
        Some("settings".into())
    } else {
        rows.iter()
            .find(|g| g.is_active)
            .map(|g| SharedString::from(format!("game:{}", g.id)))
    };
    let marker_target = active_key
        .as_deref()
        .and_then(|key| geom.borrow().marker_top(key));
    let marker_top =
        marker_target.map(|y| transition(("sidebar-indicator", "y"), y, slow, window, cx));

    let toggle_view = view.clone();
    let home_view = view.clone();
    let settings_view = view.clone();
    let hover = p.hover;
    let hover_strong = p.hover_strong;
    let press = p.press;
    let ink = p.ink;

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
            let item_key: SharedString = format!("game:{game_id}").into();
            let item_geom = geom.clone();

            let aria_name = game_name.clone();
            h_flex()
                .id(SharedString::from(format!("nav-game-{game_id}")))
                .aria_label(aria_name)
                .relative()
                .w_full()
                .h(px(36.0))
                .px(px(NAV_SPACING))
                .gap(px(NAV_SPACING * reveal))
                .items_center()
                .rounded(theme::RADIUS_CONTROL)
                .bg(if is_active {
                    hover_strong
                } else {
                    Hsla::transparent_black()
                })
                .text_color(if is_active { ink } else { p.muted })
                .cursor_pointer()
                .overflow_hidden()
                .when(collapsed, |this| {
                    this.tooltip(move |window, cx| controls::tooltip(tip_name.clone(), window, cx))
                })
                .hover(move |s| {
                    s.bg(if is_active { hover_strong } else { hover })
                        .text_color(ink)
                })
                .active(move |s| s.bg(if is_active { hover_strong } else { press }))
                .when(is_active && marker_top.is_none(), |this| {
                    this.child(controls::selection_mark(p.accent))
                })
                .on_prepaint(move |bounds, window, _| {
                    if item_geom.borrow_mut().record_item(item_key.clone(), bounds) {
                        window.request_animation_frame();
                    }
                })
                .on_click(move |_, window, cx| {
                    let game_id = game_id.clone();
                    nav_view.update(cx, |this, cx| {
                        this.select_game(game_id, window, cx);
                    });
                })
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            Icon::new(IconName::Gamepad2)
                                .size(px(16.0))
                                .text_color(if is_active { ink } else { p.muted }),
                        )
                        .when(!show_labels && has_updates, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top(px(-2.0))
                                    .right(px(-3.0))
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(p.warning),
                            )
                        }),
                )
                .when(show_labels, |this| {
                    this.child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .opacity(reveal)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(if is_active {
                                        theme::LABEL_WEIGHT
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child(game_name),
                            )
                            .when(game.enabled_badge.is_some() || has_updates, |this| {
                                this.child(
                                    h_flex()
                                        .gap(px(5.0))
                                        .items_center()
                                        .flex_shrink_0()
                                        .when_some(game.enabled_badge, |this, enabled| {
                                            this.child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(p.faint)
                                                    .font_features(theme::tabular())
                                                    .child(enabled.to_string()),
                                            )
                                        })
                                        .when(has_updates, |this| {
                                            this.child(
                                                div()
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(theme::RADIUS_CONTROL)
                                                    .bg(p.badge_warning_bg)
                                                    .text_size(px(11.0))
                                                    .font_weight(theme::LABEL_WEIGHT)
                                                    .text_color(p.badge_warning_fg)
                                                    .font_features(theme::tabular())
                                                    .child(game.updates.to_string()),
                                            )
                                        }),
                                )
                            }),
                    )
                })
        })
        .collect();

    let no_games = game_items.is_empty();
    let container_geom = geom.clone();
    let home_geom = geom.clone();
    let games_vp_geom = geom.clone();
    let settings_geom = geom;
    let toggle_aria = sidebar_toggle_aria_label(collapsed);
    let toggle_tip = if collapsed {
        "Expand sidebar (Ctrl+B)"
    } else {
        "Collapse sidebar (Ctrl+B)"
    };
    let accent = p.accent;

    v_flex()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .px(px(NAV_INSET))
        .pb(px(8.0))
        .gap(px(4.0))
        .child(
            // Top menu toggle matches Argus `nav-toggle` row.
            BaseButton::new("toggle-sidebar")
                .accessibility_label(toggle_aria)
                .w_full()
                .h(px(36.0))
                .px(px(NAV_SPACING))
                .rounded(theme::RADIUS_CONTROL)
                .text_color(p.muted)
                .cursor_pointer()
                .overflow_hidden()
                .tooltip(move |window, cx| controls::tooltip(toggle_tip, window, cx))
                .hover(move |s| s.bg(hover).text_color(ink))
                .active(move |s| s.bg(press))
                .focus_visible(move |s| {
                    s.shadow(vec![BoxShadow {
                        color: accent,
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(2.0),
                        inset: false,
                    }])
                })
                .on_click(move |_, _, cx| {
                    toggle_view.update(cx, |this, cx| {
                        this.toggle_sidebar(cx);
                    });
                })
                .child(
                    h_flex().w_full().items_center().justify_start().child(
                        Icon::new(IconName::PanelLeft)
                            .size(px(16.0))
                            .flex_shrink_0(),
                    ),
                ),
        )
        .child(
            // Shared nav column: Home pinned top, scrollable Games list, active ops + Settings at bottom.
            v_flex()
                .relative()
                .flex_1()
                .min_h_0()
                .gap(px(4.0))
                .child(
                    canvas(
                        move |bounds, window, _| {
                            if container_geom.borrow_mut().record_container(bounds.top()) {
                                window.request_animation_frame();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    h_flex()
                        .id("nav-home")
                        .aria_label("Home")
                        .relative()
                        .w_full()
                        .h(px(36.0))
                        .px(px(NAV_SPACING))
                        .gap(px(NAV_SPACING * reveal))
                        .items_center()
                        .rounded(theme::RADIUS_CONTROL)
                        .bg(if home_active {
                            hover_strong
                        } else {
                            Hsla::transparent_black()
                        })
                        .text_color(if home_active { ink } else { p.muted })
                        .cursor_pointer()
                        .overflow_hidden()
                        .when(collapsed, |this| {
                            this.tooltip(|window, cx| controls::tooltip("Home", window, cx))
                        })
                        .hover(move |s| {
                            s.bg(if home_active { hover_strong } else { hover })
                                .text_color(ink)
                        })
                        .active(move |s| s.bg(if home_active { hover_strong } else { press }))
                        .when(home_active && marker_top.is_none(), |this| {
                            this.child(controls::selection_mark(p.accent))
                        })
                        .on_prepaint(move |bounds, window, _| {
                            if home_geom.borrow_mut().record_item("home".into(), bounds) {
                                window.request_animation_frame();
                            }
                        })
                        .on_click(move |_, _, cx| {
                            home_view.update(cx, |this, cx| {
                                this.open_home(cx);
                            });
                        })
                        .child(
                            Icon::new(IconName::House)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(if home_active { ink } else { p.muted }),
                        )
                        .when(show_labels, |this| {
                            this.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .opacity(reveal)
                                    .text_size(px(13.0))
                                    .font_weight(if home_active {
                                        theme::LABEL_WEIGHT
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child("Home"),
                            )
                        }),
                )
                .when(show_labels, |this| {
                    this.child(
                        div()
                            .px(px(NAV_SPACING))
                            .pt(px(8.0))
                            .pb(px(2.0))
                            .opacity(reveal)
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.faint)
                            .child("Games"),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .on_prepaint(move |bounds, window, _| {
                            if games_vp_geom.borrow_mut().record_games_viewport(bounds) {
                                window.request_animation_frame();
                            }
                        })
                        .child(
                            div()
                                .size_full()
                                .overflow_y_scrollbar()
                                .id("sidebar-games-scroll")
                                .child(
                                    v_flex()
                                        .w_full()
                                        .gap(px(4.0))
                                        .when(no_games && show_labels, |this| {
                                            this.child(
                                                div()
                                                    .px(px(NAV_SPACING))
                                                    .py_2()
                                                    .opacity(reveal)
                                                    .text_size(px(12.0))
                                                    .text_color(p.faint)
                                                    .child(if catalog_loading {
                                                        "Loading games…"
                                                    } else {
                                                        "No games in catalog"
                                                    }),
                                            )
                                        })
                                        .children(game_items),
                                ),
                        ),
                )
                .when(active_count > 0, |this| {
                    let pct_label =
                        active_pct.map(|pct| format!("{}%", pct.round().clamp(0.0, 100.0) as u32));
                    let label_text = match &pct_label {
                        Some(pct) => format!("{active_count} active · {pct}"),
                        None => format!("{active_count} active"),
                    };
                    let tip = label_text.clone();
                    this.child(
                        div()
                            .id("sidebar-active-ops")
                            .mb(px(4.0))
                            .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                            .child(if show_labels {
                                div()
                                    .opacity(reveal)
                                    .px(px(2.0))
                                    .child(controls::state_pill(
                                        "sidebar-ops-spin",
                                        label_text,
                                        StateTone::Busy,
                                        &p,
                                    ))
                                    .into_any_element()
                            } else {
                                h_flex()
                                    .w_full()
                                    .h(px(28.0))
                                    .items_center()
                                    .justify_center()
                                    .child(controls::spinner("sidebar-ops-spin", 12.0, p.accent))
                                    .into_any_element()
                            }),
                    )
                })
                .child(
                    h_flex()
                        .id("nav-settings")
                        .aria_label("Settings")
                        .relative()
                        .w_full()
                        .h(px(36.0))
                        .px(px(NAV_SPACING))
                        .gap(px(NAV_SPACING * reveal))
                        .items_center()
                        .rounded(theme::RADIUS_CONTROL)
                        .bg(if settings_active {
                            hover_strong
                        } else {
                            Hsla::transparent_black()
                        })
                        .text_color(if settings_active { ink } else { p.muted })
                        .cursor_pointer()
                        .overflow_hidden()
                        .when(collapsed, |this| {
                            this.tooltip(|window, cx| {
                                controls::tooltip("Settings (Ctrl+,)", window, cx)
                            })
                        })
                        .hover(move |s| {
                            s.bg(if settings_active { hover_strong } else { hover })
                                .text_color(ink)
                        })
                        .active(move |s| s.bg(if settings_active { hover_strong } else { press }))
                        .when(settings_active && marker_top.is_none(), |this| {
                            this.child(controls::selection_mark(p.accent))
                        })
                        .on_prepaint(move |bounds, window, _| {
                            if settings_geom
                                .borrow_mut()
                                .record_item("settings".into(), bounds)
                            {
                                window.request_animation_frame();
                            }
                        })
                        .on_click(move |_, _, cx| {
                            settings_view.update(cx, |this, cx| {
                                this.open_settings(cx);
                            });
                        })
                        .child(
                            Icon::new(IconName::Settings)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .text_color(if settings_active { ink } else { p.muted }),
                        )
                        .when(show_labels, |this| {
                            this.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .opacity(reveal)
                                    .text_size(px(13.0))
                                    .font_weight(if settings_active {
                                        theme::LABEL_WEIGHT
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child("Settings"),
                            )
                        }),
                )
                .when_some(marker_top, |this, top| {
                    this.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(top))
                            .w(px(3.0))
                            .h(px(16.0))
                            .rounded(px(2.0))
                            .bg(p.accent),
                    )
                }),
        )
        .when(show_labels, |this| {
            this.child(
                div()
                    .px(px(NAV_SPACING))
                    .opacity(reveal)
                    .font_family(mono_family)
                    .text_size(px(11.0))
                    .text_color(p.faint)
                    .child(format!("v{APP_VERSION}")),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::GameCounts;

    #[test]
    fn sidebar_badge_uses_enabled_count_not_installed_count() {
        assert_eq!(
            sidebar_count_badge(GameCounts {
                all: 10,
                installed: 4,
                enabled: 0,
                updates: 1,
            }),
            None
        );
        assert_eq!(
            sidebar_count_badge(GameCounts {
                all: 10,
                installed: 4,
                enabled: 2,
                updates: 0,
            }),
            Some(2)
        );
    }

    #[test]
    fn sidebar_toggle_aria_label_switches_with_collapsed_state() {
        assert_eq!(sidebar_toggle_aria_label(true), "Expand sidebar");
        assert_eq!(sidebar_toggle_aria_label(false), "Collapse sidebar");
    }

    #[test]
    fn nav_geom_hides_game_marker_when_scrolled_out_of_viewport() {
        use gpui_kit::{point, size};

        let mut geom = NavGeom::default();
        geom.record_container(px(40.0));
        geom.record_games_viewport(Bounds::new(
            point(px(0.0), px(100.0)),
            size(px(200.0), px(120.0)),
        ));
        geom.record_item(
            "home".into(),
            Bounds::new(point(px(0.0), px(44.0)), size(px(200.0), px(36.0))),
        );
        geom.record_item(
            "game:visible".into(),
            Bounds::new(point(px(0.0), px(120.0)), size(px(200.0), px(36.0))),
        );
        geom.record_item(
            "game:above".into(),
            Bounds::new(point(px(0.0), px(70.0)), size(px(200.0), px(36.0))),
        );
        geom.record_item(
            "game:below".into(),
            Bounds::new(point(px(0.0), px(230.0)), size(px(200.0), px(36.0))),
        );
        geom.record_item(
            "settings".into(),
            Bounds::new(point(px(0.0), px(400.0)), size(px(200.0), px(36.0))),
        );

        assert!(geom.marker_top("home").is_some());
        assert!(geom.marker_top("settings").is_some());
        assert!(geom.marker_top("game:visible").is_some());
        assert_eq!(geom.marker_top("game:above"), None);
        assert_eq!(geom.marker_top("game:below"), None);
    }
}
