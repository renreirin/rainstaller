use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui_kit::{
    App, Bounds, BoxShadow, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, ElementExt as _, motion::transition},
    canvas,
    component::{ActiveTheme as _, Icon, h_flex, scroll::ScrollableElement as _, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus};

use crate::{
    controls::{self, StateTone},
    state::{
        AppModel, GameCounts, OpsModel, UpdateDialogMode, WorkspaceView, normalize_version_tag,
        should_show_update_pill,
    },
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

#[derive(Clone, Debug, PartialEq)]
pub struct SidebarUpdatePill {
    pub version: String,
    pub label: String,
    pub tooltip: String,
    pub progress: Option<f32>,
    pub filled: bool,
}

pub(crate) fn sidebar_update_pill(
    status: &AppUpdateStatus,
    dismissed: Option<&str>,
) -> Option<SidebarUpdatePill> {
    if !should_show_update_pill(status, dismissed) {
        return None;
    }
    match status {
        AppUpdateStatus::Downloading {
            info,
            downloaded,
            total,
        } => {
            let ver = normalize_version_tag(&info.latest_version).to_string();
            let progress = total
                .filter(|&t| t > 0)
                .map(|t| (*downloaded as f32 / t as f32).clamp(0.0, 1.0));
            let label = match progress {
                Some(pct) => format!("Updating… {}%", (pct * 100.0).round() as u32),
                None => "Downloading…".to_string(),
            };
            Some(SidebarUpdatePill {
                tooltip: format!(
                    "Downloading Rainstaller v{ver} — click for details, right-click to dismiss"
                ),
                version: ver,
                label,
                progress,
                filled: false,
            })
        }
        AppUpdateStatus::Ready(pending) => {
            let ver = normalize_version_tag(&pending.version).to_string();
            Some(SidebarUpdatePill {
                tooltip: format!(
                    "Rainstaller v{ver} ready — click to review & restart, right-click to dismiss"
                ),
                version: ver,
                label: "Restart to update".to_string(),
                progress: None,
                filled: true,
            })
        }
        AppUpdateStatus::Available(info) => {
            let ver = normalize_version_tag(&info.latest_version).to_string();
            Some(SidebarUpdatePill {
                tooltip: format!(
                    "Rainstaller v{ver} available — click to view, right-click to dismiss"
                ),
                label: format!("Update v{ver}"),
                version: ver,
                progress: None,
                filled: true,
            })
        }
        _ => None,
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
    let (
        collapsed,
        catalog_loading,
        home_active,
        settings_active,
        rows,
        active_count,
        active_pct,
        update_pill,
    ) = {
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
        let update_pill = sidebar_update_pill(
            &app.app_update_status,
            app.config.dismissed_update_version.as_deref(),
        );
        (
            app.sidebar_collapsed,
            app.catalog_loading,
            app.active_view == WorkspaceView::Home,
            app.active_view == WorkspaceView::Settings,
            rows,
            active_count,
            active_pct,
            update_pill,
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
    let update_view = view.clone();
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
        .when(update_pill.is_some() || show_labels, |this| {
            this.child(if let Some(pill) = update_pill {
                let open_view = update_view.clone();
                let dismiss_view = update_view;
                let dismiss_version = pill.version.clone();
                let tip = pill.tooltip.clone();
                let aria = pill.tooltip.clone();
                let on_accent = p.on_accent;
                let accent_hover = controls::brighter(accent);
                let layer = p.layer;
                let stroke = p.stroke;

                if show_labels {
                    let filled = pill.filled;
                    BaseButton::new("sidebar-update-pill")
                        .accessibility_label(aria)
                        .relative()
                        .w_full()
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded(theme::RADIUS_PILL)
                        .overflow_hidden()
                        .opacity(reveal)
                        .cursor_pointer()
                        .text_color(if filled { on_accent } else { ink })
                        .when(filled, |b| {
                            b.bg(accent)
                                .hover(move |s| s.bg(accent_hover))
                                .active(|s| s.opacity(0.9))
                        })
                        .when(!filled, |b| {
                            b.bg(layer)
                                .border_1()
                                .border_color(stroke)
                                .hover(move |s| s.bg(hover))
                                .active(move |s| s.bg(press))
                                .when_some(pill.progress, |b, progress| {
                                    b.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_0()
                                            .bottom_0()
                                            .w(relative(progress))
                                            .bg(accent.opacity(0.22)),
                                    )
                                })
                        })
                        .focus_visible(move |s| {
                            s.shadow(vec![BoxShadow {
                                color: accent,
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(2.0),
                                inset: false,
                            }])
                        })
                        .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        .on_click(move |_, _, cx| {
                            open_view.update(cx, |this, cx| {
                                this.open_update_dialog(UpdateDialogMode::Update, cx);
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                            cx.stop_propagation();
                            let version = dismiss_version.clone();
                            dismiss_view.update(cx, |this, cx| {
                                this.dismiss_update_version(version, cx);
                            });
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .h_full()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .child(
                                    Icon::new(IconName::ArrowDownToLine)
                                        .size(px(13.0))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .font_weight(theme::LABEL_WEIGHT)
                                        .font_features(theme::tabular())
                                        .child(pill.label),
                                ),
                        )
                        .into_any_element()
                } else {
                    let icon_color = if pill.filled { accent } else { ink };
                    BaseButton::new("sidebar-update-pill-compact")
                        .accessibility_label(aria)
                        .w_full()
                        .h(px(32.0))
                        .rounded(theme::RADIUS_CONTROL)
                        .text_color(icon_color)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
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
                        .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        .on_click(move |_, _, cx| {
                            open_view.update(cx, |this, cx| {
                                this.open_update_dialog(UpdateDialogMode::Update, cx);
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                            cx.stop_propagation();
                            let version = dismiss_version.clone();
                            dismiss_view.update(cx, |this, cx| {
                                this.dismiss_update_version(version, cx);
                            });
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .h_full()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .child(
                                            Icon::new(IconName::ArrowDownToLine)
                                                .size(px(16.0))
                                                .text_color(icon_color),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(-2.0))
                                                .right(px(-3.0))
                                                .size(px(6.0))
                                                .rounded_full()
                                                .bg(accent),
                                        ),
                                ),
                        )
                        .into_any_element()
                }
            } else {
                div()
                    .px(px(NAV_SPACING))
                    .opacity(reveal)
                    .font_family(mono_family)
                    .text_size(px(11.0))
                    .text_color(p.faint)
                    .child(format!("v{APP_VERSION}"))
                    .into_any_element()
            })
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

    #[test]
    fn sidebar_footer_pill_tracks_downloading_ready_available_and_dismissed() {
        use rainstaller_core::{AppUpdateStatus, PendingUpdate, UpdateInfo};

        let info = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            ..Default::default()
        };
        let info_016 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "0.1.6".into(),
            has_update: true,
            ..Default::default()
        };
        let pending = PendingUpdate {
            version: "v0.1.5".into(),
            sha256: "a".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };

        assert_eq!(sidebar_update_pill(&AppUpdateStatus::Idle, None), None);
        assert_eq!(sidebar_update_pill(&AppUpdateStatus::Checking, None), None);

        // Downloading with known total
        let dl = sidebar_update_pill(
            &AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 42,
                total: Some(100),
            },
            None,
        )
        .expect("downloading pill");
        assert_eq!(dl.version, "0.1.5");
        assert_eq!(dl.label, "Updating… 42%");
        assert!(!dl.filled);
        assert_eq!(dl.progress, Some(0.42));
        assert!(dl.tooltip.contains("0.1.5"));

        // Downloading with unknown total
        let dl_unknown = sidebar_update_pill(
            &AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 42,
                total: None,
            },
            None,
        )
        .expect("downloading unknown pill");
        assert_eq!(dl_unknown.label, "Downloading…");
        assert_eq!(dl_unknown.progress, None);
        assert!(!dl_unknown.filled);

        // Ready
        let ready = sidebar_update_pill(&AppUpdateStatus::Ready(pending.clone()), None)
            .expect("ready pill");
        assert_eq!(ready.version, "0.1.5");
        assert_eq!(ready.label, "Restart to update");
        assert!(ready.filled);
        assert_eq!(ready.progress, None);
        assert!(ready.tooltip.contains("0.1.5"));

        // Available
        let avail = sidebar_update_pill(&AppUpdateStatus::Available(info.clone()), None)
            .expect("available pill");
        assert_eq!(avail.version, "0.1.5");
        assert_eq!(avail.label, "Update v0.1.5");
        assert!(avail.filled);
        assert_eq!(avail.progress, None);

        // Dismissed matching version hides pill; newer version resurfaces
        assert_eq!(
            sidebar_update_pill(&AppUpdateStatus::Ready(pending), Some("0.1.5")),
            None
        );
        assert_eq!(
            sidebar_update_pill(&AppUpdateStatus::Available(info), Some("v0.1.5")),
            None
        );
        let newer = sidebar_update_pill(&AppUpdateStatus::Available(info_016), Some("0.1.5"))
            .expect("newer version resurfaces");
        assert_eq!(newer.version, "0.1.6");
        assert_eq!(newer.label, "Update v0.1.6");
    }
}
