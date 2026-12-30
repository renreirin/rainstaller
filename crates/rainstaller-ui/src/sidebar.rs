use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::{
    App, Bounds, BoxShadow, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, ElementExt as _, Tab, Tabs, motion::transition},
    component::{Icon, h_flex, scroll::ScrollableElement as _, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::{SIDEBAR_WIDTH_DEFAULT, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};

use crate::{
    controls::{self, StateTone},
    game_header,
    state::{AppModel, GameCounts, OpsModel, WorkspaceView},
    theme,
    window::RainstallerWindow,
};

pub const SIDEBAR_RAIL: f32 = 48.0;
pub const SIDEBAR_MIN: f32 = SIDEBAR_WIDTH_MIN;
pub const SIDEBAR_DEFAULT: f32 = SIDEBAR_WIDTH_DEFAULT;
pub const SIDEBAR_MAX: f32 = SIDEBAR_WIDTH_MAX;

/// Hysteresis decides which side to settle on when released without moving the
/// divider while the pointer is still down.
const SIDEBAR_MIDPOINT: f32 = (SIDEBAR_RAIL + SIDEBAR_MIN) / 2.0;
const SIDEBAR_HYSTERESIS: f32 = 4.0;
const SIDEBAR_STEP: f32 = 16.0;

const NAV_INSET: f32 = 4.0;
const NAV_SPACING: f32 = 12.0;
const GEOM_EPS: f32 = 0.5;

/// Smoothly reveals labels across the rail-to-minimum width transition.
pub fn label_progress(width: f32) -> f32 {
    let t = ((width - SIDEBAR_RAIL) / (SIDEBAR_MIN - SIDEBAR_RAIL)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Resizable Fluent 2 side navigation state with hysteresis snapping between
/// the icon rail and labelled pane widths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideNav {
    width: f32,
    expanded: bool,
    /// Last accepted labelled width, restored on toggle even if a drag swept
    /// through intermediate widths before collapsing.
    last_expanded: f32,
}

impl SideNav {
    pub fn new(expanded: bool, saved_width: f32) -> Self {
        let last_expanded = if saved_width.is_finite() {
            saved_width.round().clamp(SIDEBAR_MIN, SIDEBAR_MAX)
        } else {
            SIDEBAR_DEFAULT
        };
        Self {
            width: if expanded {
                last_expanded
            } else {
                SIDEBAR_RAIL
            },
            expanded,
            last_expanded,
        }
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn last_expanded(&self) -> f32 {
        self.last_expanded
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.expanded = expanded;
        self.width = if expanded {
            self.last_expanded
        } else {
            SIDEBAR_RAIL
        };
    }

    /// Follows the pointer continuously across the rail-to-pane gap.
    pub fn drag_to(&mut self, width: f32) {
        let threshold = if self.expanded() {
            SIDEBAR_MIDPOINT - SIDEBAR_HYSTERESIS
        } else {
            SIDEBAR_MIDPOINT + SIDEBAR_HYSTERESIS
        };
        self.expanded = width >= threshold;
        self.width = width.clamp(SIDEBAR_RAIL, SIDEBAR_MAX);
    }

    pub fn finish_drag(&mut self) {
        if self.expanded() {
            self.last_expanded = self.width.round().max(SIDEBAR_MIN);
        }
        self.set_expanded(self.expanded);
    }

    pub fn reset(&mut self) {
        *self = Self::new(true, SIDEBAR_DEFAULT);
    }

    /// Arrow keys stop at the smallest labelled width before crossing to the rail.
    pub fn step(&mut self, wider: bool) {
        if !wider && self.width <= SIDEBAR_MIN {
            self.set_expanded(false);
        } else {
            *self = Self::new(
                true,
                self.width + if wider { SIDEBAR_STEP } else { -SIDEBAR_STEP },
            );
        }
    }
}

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

#[allow(clippy::too_many_arguments)]
pub fn render_sidebar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    width: f32,
    expanded: bool,
    dragging: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (catalog_loading, home_active, settings_active, rows, active_count, active_pct) = {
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
            app.catalog_loading,
            app.active_view == WorkspaceView::Home,
            app.active_view == WorkspaceView::Settings,
            rows,
            active_count,
            active_pct,
        )
    };

    let collapsed = !expanded;
    let p = theme::shell_palette(cx);
    let slow = theme::transition_slow(cx);
    let reveal = label_progress(width);
    let show_labels = reveal > 0.0;
    let label_gap = NAV_SPACING * reveal * reveal;
    let show_row_tip = collapsed || width < SIDEBAR_DEFAULT;
    let total_tabs = 2 + rows.len();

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
    let splitter_down_view = view.clone();
    let splitter_key_view = view.clone();
    let hover = p.hover;
    let hover_strong = p.hover_strong;
    let press = p.press;
    let ink = p.ink;
    let accent = p.accent;

    let game_items: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(index, game)| {
            let game_id = game.id;
            let game_name = game.name;
            let has_updates = game.updates > 0;
            let shortcut_suffix = if index < 9 {
                format!(" (Ctrl+{})", index + 1)
            } else {
                String::new()
            };
            let tip_name = if has_updates {
                let noun = if game.updates == 1 {
                    "update"
                } else {
                    "updates"
                };
                format!("{game_name}{shortcut_suffix} · {} {noun}", game.updates)
            } else {
                format!("{game_name}{shortcut_suffix}")
            };
            let is_active = game.is_active;
            let nav_view = view.clone();
            let ctx_view = view.clone();
            let ctx_gid = game_id.clone();
            let ctx_id = SharedString::from(format!("nav-game-ctx-{game_id}"));
            let item_key: SharedString = format!("game:{game_id}").into();
            let item_geom = geom.clone();
            let aria_name = game_name.clone();

            let tab = Tab::new(SharedString::from(format!("nav-game-{game_id}")))
                .selected(is_active)
                .set_position(index + 2, total_tabs)
                .accessibility_label(aria_name)
                .relative()
                .flex()
                .w_full()
                .h(px(36.0))
                .px(px(NAV_SPACING))
                .gap(px(label_gap))
                .items_center()
                .justify_start()
                .rounded(theme::RADIUS_CONTROL)
                .bg(if is_active {
                    hover_strong
                } else {
                    Hsla::transparent_black()
                })
                .text_color(if is_active { ink } else { p.muted })
                .cursor_pointer()
                .overflow_hidden()
                .when(show_row_tip, |this| {
                    this.tooltip(move |window, cx| controls::tooltip(tip_name.clone(), window, cx))
                })
                .hover(move |s| {
                    s.bg(if is_active { hover_strong } else { hover })
                        .text_color(ink)
                })
                .active(move |s| s.bg(if is_active { hover_strong } else { press }))
                .focus_visible(move |s| {
                    s.shadow(vec![BoxShadow {
                        color: accent,
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(2.0),
                        inset: true,
                    }])
                })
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
                                    .font_weight(FontWeight::NORMAL)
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
                });

            // Tab defers `.id(self.id)` until render(), so host the context-menu click on a wrapper div.
            div().id(ctx_id).w_full().child(tab).on_mouse_down(
                MouseButton::Right,
                move |event, window, cx| {
                    cx.stop_propagation();
                    let items =
                        game_header::build_game_context_menu(ctx_view.clone(), ctx_gid.clone(), cx);
                    ctx_view.update(cx, |this, cx| {
                        this.open_context_menu(event.position, items, window, cx);
                    });
                },
            )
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

    let splitter_focus = window
        .use_keyed_state("nav-splitter-focus", cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        })
        .read(cx)
        .clone();
    let splitter_shown = dragging || splitter_focus.is_focused(window);
    let splitter_grip = div()
        .absolute()
        .top(relative(0.5))
        .mt(px(-16.0))
        .left(px(3.0))
        .w(px(2.0))
        .h(px(32.0))
        .rounded(px(1.0))
        .bg(if dragging { accent } else { p.stroke_strong })
        .when(!splitter_shown, |grip| {
            grip.opacity(0.0)
                .group_hover("nav-splitter", |style| style.opacity(1.0))
        });
    let splitter = div()
        .id("nav-splitter")
        .group("nav-splitter")
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(-4.0))
        .w(px(8.0))
        .cursor_col_resize()
        .track_focus(&splitter_focus)
        .role(Role::Splitter)
        .aria_label("Resize sidebar")
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                // Stopping propagation also skips default focus transfer.
                splitter_focus.focus(window, cx);
                if event.click_count >= 2 {
                    splitter_down_view.update(cx, |this, cx| {
                        this.reset_sidebar_width(cx);
                    });
                } else {
                    let pos = event.position;
                    splitter_down_view.update(cx, |this, cx| {
                        this.begin_sidebar_drag(pos, window, cx);
                    });
                }
                cx.stop_propagation();
            },
        )
        .on_key_down(move |event: &KeyDownEvent, _, cx| {
            let key = event.keystroke.key.as_str();
            let handled =
                splitter_key_view.update(cx, |this, cx| this.handle_sidebar_splitter_key(key, cx));
            if handled {
                cx.stop_propagation();
            }
        })
        .child(splitter_grip);

    v_flex()
        .relative()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .px(px(NAV_INSET))
        .pb(px(8.0))
        .gap(px(4.0))
        .child(
            BaseButton::new("toggle-sidebar")
                .accessibility_label(toggle_aria)
                .aria_expanded(expanded)
                .w_full()
                .h(px(36.0))
                .px(px(NAV_SPACING))
                .flex()
                .items_center()
                .justify_start()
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
                        inset: true,
                    }])
                })
                .on_click(move |_, _, cx| {
                    toggle_view.update(cx, |this, cx| {
                        this.toggle_sidebar(cx);
                    });
                })
                .child(Icon::new(IconName::Menu).size(px(16.0)).flex_shrink_0()),
        )
        .child(
            // Fluent 2 vertical Tabs rail: Home pinned top, scrollable Games list, active ops + Settings at bottom.
            Tabs::new("sidebar-navigation")
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(4.0))
                .on_prepaint(move |bounds, window, _| {
                    if container_geom.borrow_mut().record_container(bounds.top()) {
                        window.request_animation_frame();
                    }
                })
                .child(
                    Tab::new("nav-home")
                        .selected(home_active)
                        .set_position(1, total_tabs)
                        .accessibility_label("Home")
                        .relative()
                        .flex()
                        .w_full()
                        .h(px(36.0))
                        .px(px(NAV_SPACING))
                        .gap(px(label_gap))
                        .items_center()
                        .justify_start()
                        .rounded(theme::RADIUS_CONTROL)
                        .bg(if home_active {
                            hover_strong
                        } else {
                            Hsla::transparent_black()
                        })
                        .text_color(if home_active { ink } else { p.muted })
                        .cursor_pointer()
                        .overflow_hidden()
                        .when(show_row_tip, |this| {
                            this.tooltip(|window, cx| {
                                controls::tooltip("Home (Ctrl+0)", window, cx)
                            })
                        })
                        .hover(move |s| {
                            s.bg(if home_active { hover_strong } else { hover })
                                .text_color(ink)
                        })
                        .active(move |s| s.bg(if home_active { hover_strong } else { press }))
                        .focus_visible(move |s| {
                            s.shadow(vec![BoxShadow {
                                color: accent,
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(2.0),
                                inset: true,
                            }])
                        })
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
                                    .font_weight(FontWeight::NORMAL)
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
                            .overflow_hidden()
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
                    Tab::new("nav-settings")
                        .selected(settings_active)
                        .set_position(total_tabs, total_tabs)
                        .accessibility_label("Settings")
                        .relative()
                        .flex()
                        .w_full()
                        .h(px(36.0))
                        .px(px(NAV_SPACING))
                        .gap(px(label_gap))
                        .items_center()
                        .justify_start()
                        .rounded(theme::RADIUS_CONTROL)
                        .bg(if settings_active {
                            hover_strong
                        } else {
                            Hsla::transparent_black()
                        })
                        .text_color(if settings_active { ink } else { p.muted })
                        .cursor_pointer()
                        .overflow_hidden()
                        .when(show_row_tip, |this| {
                            this.tooltip(|window, cx| {
                                controls::tooltip("Settings (Ctrl+,)", window, cx)
                            })
                        })
                        .hover(move |s| {
                            s.bg(if settings_active { hover_strong } else { hover })
                                .text_color(ink)
                        })
                        .active(move |s| s.bg(if settings_active { hover_strong } else { press }))
                        .focus_visible(move |s| {
                            s.shadow(vec![BoxShadow {
                                color: accent,
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(2.0),
                                inset: true,
                            }])
                        })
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
                                    .font_weight(FontWeight::NORMAL)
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
        .child(splitter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::GameCounts;

    #[test]
    fn drag_can_reverse_and_toggle_remembers_last_release() {
        let mut nav = SideNav::new(false, SIDEBAR_DEFAULT);
        nav.drag_to(64.0);
        assert!(!nav.expanded());
        assert_eq!(nav.width(), 64.0);
        nav.drag_to(68.0);
        assert!(nav.expanded());
        assert_eq!(nav.width(), 68.0);
        nav.drag_to(64.0);
        assert!(nav.expanded());
        assert_eq!(nav.width(), 64.0);
        nav.drag_to(59.0);
        assert!(!nav.expanded());
        nav.drag_to(105.6);
        nav.finish_drag();
        nav.drag_to(82.0);
        nav.drag_to(48.0);
        nav.finish_drag();
        assert!(!nav.expanded());
        nav.set_expanded(true);
        assert_eq!(nav.width(), 106.0);
        assert_eq!(nav.last_expanded(), 106.0);
    }

    #[test]
    fn drag_follows_pointer_continuously_and_snaps_on_release() {
        for (start, end, rest) in [
            (true, 59.0, SIDEBAR_RAIL),
            (true, 61.0, SIDEBAR_MIN),
            (false, 66.0, SIDEBAR_RAIL),
            (false, 68.0, SIDEBAR_MIN),
        ] {
            let mut nav = SideNav::new(start, SIDEBAR_DEFAULT);
            let origin = if start { SIDEBAR_MIN } else { SIDEBAR_RAIL };
            for i in 0..=64 {
                let x = origin + (end - origin) * (i as f32 / 64.0);
                nav.drag_to(x);
                assert_eq!(nav.width(), x);
            }
            nav.finish_drag();
            assert_eq!(nav.width(), rest);
        }
    }

    #[test]
    fn label_progress_fades_smoothly_across_rail_to_min_gap() {
        assert_eq!(label_progress(SIDEBAR_RAIL), 0.0);
        assert_eq!(label_progress(SIDEBAR_MIN), 1.0);
        assert_eq!(label_progress(SIDEBAR_DEFAULT), 1.0);
        for x in SIDEBAR_RAIL as i32..SIDEBAR_MIN as i32 {
            let delta = label_progress(x as f32 + 1.0) - label_progress(x as f32);
            assert!(delta > 0.0 && delta < 0.05);
        }
    }

    #[test]
    fn keyboard_steps_stop_at_min_and_max_and_cross_gap() {
        let mut nav = SideNav::new(true, 84.0);
        nav.step(false);
        assert_eq!(nav.width(), SIDEBAR_MIN);
        nav.step(false);
        nav.step(false);
        assert_eq!(nav.width(), SIDEBAR_RAIL);
        assert!(!nav.expanded());
        nav.step(true);
        assert_eq!(nav.width(), SIDEBAR_MIN);
        assert!(nav.expanded());
        nav.drag_to(SIDEBAR_MAX + 100.0);
        nav.step(true);
        assert_eq!(nav.width(), SIDEBAR_MAX);
    }

    #[test]
    fn restore_bounds_saved_widths_and_reset_restores_default() {
        for (saved, expected) in [
            (150.0, 150.0),
            (0.0, SIDEBAR_MIN),
            (500.0, SIDEBAR_MAX),
            (f32::NAN, SIDEBAR_DEFAULT),
            (f32::INFINITY, SIDEBAR_DEFAULT),
        ] {
            assert_eq!(SideNav::new(true, saved).width(), expected);
        }
        let mut nav = SideNav::new(false, 260.0);
        assert_eq!(nav.width(), SIDEBAR_RAIL);
        nav.reset();
        assert!(nav.expanded());
        assert_eq!(nav.width(), SIDEBAR_DEFAULT);
        assert_eq!(nav.last_expanded(), SIDEBAR_DEFAULT);
    }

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
