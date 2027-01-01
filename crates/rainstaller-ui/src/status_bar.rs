use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, Entity, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, ElementExt as _},
    component::{Icon, h_flex},
    div, point,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus, CatalogSource};

use crate::{
    controls::{self, StateTone},
    menus::{FlyoutItem, MenuEntry},
    state::{
        AppModel, OpenContextMenu, UpdateDialogMode, normalize_version_tag, should_show_update_pill,
    },
    theme,
    window::RainstallerWindow,
};

const STATUS_BAR_NARROW_WIDTH: Pixels = px(640.0);

pub(crate) fn is_narrow_status_bar(viewport_width: Pixels) -> bool {
    viewport_width < STATUS_BAR_NARROW_WIDTH
}

pub(crate) fn status_bar_gap(narrow: bool) -> Pixels {
    px(if narrow { 4.0 } else { 20.0 })
}

pub(crate) fn status_bar_px(narrow: bool) -> Pixels {
    px(if narrow { 8.0 } else { 16.0 })
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatusBarUpdatePill {
    pub version: String,
    pub label: String,
    pub tooltip: String,
    pub progress: Option<f32>,
    pub filled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusBarCatalogPill {
    pub label: &'static str,
    pub tone: StateTone,
    pub tooltip: String,
    pub clickable: bool,
}

pub(crate) fn format_version_pill(version: &str) -> String {
    format!("v{}", normalize_version_tag(version))
}

pub(crate) fn version_pill_tooltip(version: &str) -> String {
    let ver = normalize_version_tag(version);
    format!("Rainstaller v{ver}\nClick to see what's new; right-click to copy version")
}

pub(crate) fn status_bar_update_pill(
    status: &AppUpdateStatus,
    dismissed: Option<&str>,
) -> Option<StatusBarUpdatePill> {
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
            Some(StatusBarUpdatePill {
                tooltip: format!(
                    "Downloading Rainstaller v{ver}\nClick for details; right-click for options"
                ),
                version: ver,
                label,
                progress,
                filled: false,
            })
        }
        AppUpdateStatus::Ready(pending) => {
            let ver = normalize_version_tag(&pending.version).to_string();
            Some(StatusBarUpdatePill {
                tooltip: format!(
                    "Rainstaller v{ver} ready\nClick to review & restart; right-click for options"
                ),
                version: ver,
                label: "Restart to update".to_string(),
                progress: None,
                filled: true,
            })
        }
        AppUpdateStatus::Available(info) => {
            let ver = normalize_version_tag(&info.latest_version).to_string();
            Some(StatusBarUpdatePill {
                tooltip: format!(
                    "Rainstaller v{ver} available\nClick to view; right-click for options"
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

pub(crate) fn status_bar_catalog_pill(
    source: CatalogSource,
    loading: bool,
    offline_error: Option<&str>,
) -> StatusBarCatalogPill {
    if loading {
        return StatusBarCatalogPill {
            label: "Syncing…",
            tone: StateTone::Busy,
            tooltip: "Refreshing remote catalog…".to_string(),
            clickable: false,
        };
    }

    let (label, tone, summary) = match source {
        CatalogSource::Remote => (
            "Online",
            StateTone::Ok,
            "Connected to remote catalog".to_string(),
        ),
        CatalogSource::Cache if offline_error.is_some() => (
            "Offline copy",
            StateTone::Warn,
            format!(
                "Offline — showing saved catalog: {}",
                offline_error.unwrap_or_default()
            ),
        ),
        CatalogSource::Cache => (
            "Saved copy",
            StateTone::Neutral,
            "Showing saved catalog copy".to_string(),
        ),
        CatalogSource::None => (
            "Offline",
            StateTone::Danger,
            offline_error
                .map(|err| format!("Offline — no saved catalog available: {err}"))
                .unwrap_or_else(|| "Offline — no saved catalog available".to_string()),
        ),
    };

    StatusBarCatalogPill {
        label,
        tone,
        tooltip: format!("{summary}\nClick to refresh catalog"),
        clickable: true,
    }
}

fn build_update_pill_context_menu(
    view: Entity<RainstallerWindow>,
    version: String,
) -> Vec<FlyoutItem> {
    let open_view = view.clone();
    vec![
        FlyoutItem::Action(
            MenuEntry::new("View")
                .icon(IconName::ArrowDownToLine)
                .on_click(move |_, cx| {
                    open_view.update(cx, |this, cx| {
                        this.open_update_dialog(UpdateDialogMode::Update, cx);
                    });
                }),
        ),
        FlyoutItem::Action(MenuEntry::new("Dismiss").icon(IconName::Close).on_click(
            move |_, cx| {
                let version = version.clone();
                view.update(cx, |this, cx| {
                    this.dismiss_update_version(version, cx);
                });
            },
        )),
    ]
}

pub fn render_status_bar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let narrow = is_narrow_status_bar(window.viewport_size().width);
    let (catalog_source, catalog_loading, offline_error, update_pill) = {
        let app = app_entity.read(cx);
        (
            app.catalog_source,
            app.catalog_loading,
            app.offline_error.clone(),
            status_bar_update_pill(
                &app.app_update_status,
                app.config.dismissed_update_version.as_deref(),
            ),
        )
    };

    let p = theme::shell_palette(cx);
    let hover = p.hover;
    let press = p.press;
    let ink = p.ink;
    let muted = p.muted;
    let stroke = p.stroke;
    let accent = p.accent;
    let on_accent = p.on_accent;

    let left_pill: AnyElement = if let Some(pill) = update_pill {
        let open_view = view.clone();
        let ctx_open_view = view.clone();
        let key_open_view = view.clone();
        let dismiss_version = pill.version.clone();
        let key_dismiss_version = pill.version.clone();
        let tip = pill.tooltip.clone();
        let aria = pill.tooltip.clone();
        let filled = pill.filled;
        let progress = pill.progress;
        let pill_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let pill_bounds_action = Rc::clone(&pill_bounds);

        BaseButton::new("statusbar-update-pill")
            .accessibility_label(aria)
            .relative()
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(20.0))
            .my(px(-2.0))
            .px(px(8.0))
            .rounded_full()
            .overflow_hidden()
            .text_size(px(12.0))
            .font_features(theme::tabular())
            .text_color(if filled { on_accent } else { ink })
            .cursor_pointer()
            .when(filled, |b| {
                b.bg(accent)
                    .hover(|s| s.opacity(0.92))
                    .active(|s| s.opacity(0.88))
            })
            .when(!filled, |b| {
                b.border_1()
                    .border_color(stroke)
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(press))
                    .when_some(progress, |b, progress| {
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
            .on_action(move |_: &OpenContextMenu, window, cx| {
                let anchor = pill_bounds_action
                    .get()
                    .map(|bounds| bounds.origin)
                    .unwrap_or_else(|| point(px(16.0), window.viewport_size().height - px(28.0)));
                let items = build_update_pill_context_menu(
                    key_open_view.clone(),
                    key_dismiss_version.clone(),
                );
                key_open_view.update(cx, |this, cx| {
                    this.open_keyboard_context_menu(anchor, items, window, cx);
                });
            })
            .child(
                Icon::new(IconName::ArrowDownToLine)
                    .size(px(12.0))
                    .flex_shrink_0(),
            )
            .child(pill.label)
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let items =
                    build_update_pill_context_menu(ctx_open_view.clone(), dismiss_version.clone());
                ctx_open_view.update(cx, |this, cx| {
                    this.open_context_menu(event.position, items, window, cx);
                });
            })
            .on_prepaint(move |bounds, _, _| {
                pill_bounds.set(Some(bounds));
            })
            .into_any_element()
    } else {
        let open_view = view.clone();
        let copy_view = view.clone();
        let tip = version_pill_tooltip(APP_VERSION);
        let aria = tip.clone();

        BaseButton::new("statusbar-version-pill")
            .accessibility_label(aria)
            .flex()
            .items_center()
            .h(px(20.0))
            .my(px(-2.0))
            .px(px(8.0))
            .border_1()
            .border_color(stroke)
            .rounded_full()
            .text_size(px(12.0))
            .text_color(muted)
            .font_features(theme::tabular())
            .cursor_pointer()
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
            .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
            .on_click(move |_, _, cx| {
                open_view.update(cx, |this, cx| {
                    this.open_whats_new_dialog(cx);
                });
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                copy_view.update(cx, |this, cx| {
                    this.copy_app_version(cx);
                });
            })
            .child(format_version_pill(APP_VERSION))
            .into_any_element()
    };

    let catalog_pill =
        status_bar_catalog_pill(catalog_source, catalog_loading, offline_error.as_deref());
    let dot_color = match catalog_pill.tone {
        StateTone::Ok => p.success,
        StateTone::Warn => p.warning,
        StateTone::Danger => p.danger,
        StateTone::Busy => p.accent,
        StateTone::Neutral => p.faint,
    };
    let catalog_tip = catalog_pill.tooltip.clone();
    let catalog_aria = catalog_pill.tooltip;
    let catalog_clickable = catalog_pill.clickable;
    let catalog_view = view;

    let catalog_el = BaseButton::new("statusbar-catalog-status")
        .accessibility_label(catalog_aria)
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(20.0))
        .my(px(-2.0))
        .px(px(8.0))
        .border_1()
        .border_color(stroke)
        .rounded_full()
        .text_size(px(12.0))
        .text_color(muted)
        .whitespace_nowrap()
        .when(catalog_clickable, |b| {
            b.cursor_pointer()
                .hover(move |s| s.bg(hover).text_color(ink))
                .active(move |s| s.bg(press))
        })
        .disabled(!catalog_clickable)
        .focus_visible(move |s| {
            s.shadow(vec![BoxShadow {
                color: accent,
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(2.0),
                inset: false,
            }])
        })
        .tooltip(move |window, cx| controls::tooltip(catalog_tip.clone(), window, cx))
        .when(catalog_clickable, |b| {
            b.on_click(move |_, _, cx| {
                catalog_view.update(cx, |this, cx| {
                    this.refresh_catalog(true, cx);
                });
            })
        })
        .child(if catalog_pill.tone == StateTone::Busy {
            controls::spinner("statusbar-catalog-spin", 10.0, accent)
        } else {
            div()
                .size(px(6.0))
                .rounded_full()
                .bg(dot_color)
                .flex_shrink_0()
                .into_any_element()
        })
        .child(catalog_pill.label);

    h_flex()
        .w_full()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap(status_bar_gap(narrow))
        .pt(px(6.0))
        .pb(px(8.0))
        .px(status_bar_px(narrow))
        .text_size(px(12.0))
        .whitespace_nowrap()
        .child(left_pill)
        .child(catalog_el)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainstaller_core::{AppUpdateStatus, CatalogSource, PendingUpdate, UpdateInfo};

    #[test]
    fn version_pill_formats_label_and_two_line_tooltip() {
        assert_eq!(format_version_pill("0.1.4"), "v0.1.4");
        assert_eq!(format_version_pill("v0.1.4"), "v0.1.4");
        assert_eq!(
            version_pill_tooltip("0.1.4"),
            "Rainstaller v0.1.4\nClick to see what's new; right-click to copy version"
        );
    }

    #[test]
    fn status_bar_update_pill_tracks_downloading_ready_available_and_dismissed() {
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

        assert_eq!(status_bar_update_pill(&AppUpdateStatus::Idle, None), None);
        assert_eq!(
            status_bar_update_pill(&AppUpdateStatus::Checking, None),
            None
        );

        let dl = status_bar_update_pill(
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

        let dl_unknown = status_bar_update_pill(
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

        let ready = status_bar_update_pill(&AppUpdateStatus::Ready(pending.clone()), None)
            .expect("ready pill");
        assert_eq!(ready.version, "0.1.5");
        assert_eq!(ready.label, "Restart to update");
        assert!(ready.filled);
        assert_eq!(ready.progress, None);
        assert!(ready.tooltip.contains("0.1.5"));

        let avail = status_bar_update_pill(&AppUpdateStatus::Available(info.clone()), None)
            .expect("available pill");
        assert_eq!(avail.version, "0.1.5");
        assert_eq!(avail.label, "Update v0.1.5");
        assert!(avail.filled);
        assert_eq!(avail.progress, None);

        assert_eq!(
            status_bar_update_pill(&AppUpdateStatus::Ready(pending), Some("0.1.5")),
            None
        );
        assert_eq!(
            status_bar_update_pill(&AppUpdateStatus::Available(info), Some("v0.1.5")),
            None
        );
        let newer = status_bar_update_pill(&AppUpdateStatus::Available(info_016), Some("0.1.5"))
            .expect("newer version resurfaces");
        assert_eq!(newer.version, "0.1.6");
        assert_eq!(newer.label, "Update v0.1.6");
    }

    #[test]
    fn status_bar_spacing_switches_at_narrow_threshold() {
        assert!(is_narrow_status_bar(px(639.0)));
        assert!(!is_narrow_status_bar(px(640.0)));
        assert_eq!(status_bar_gap(false), px(20.0));
        assert_eq!(status_bar_gap(true), px(4.0));
        assert_eq!(status_bar_px(false), px(16.0));
        assert_eq!(status_bar_px(true), px(8.0));
    }

    #[test]
    fn status_bar_catalog_pill_maps_all_sources_and_loading_state() {
        let syncing = status_bar_catalog_pill(CatalogSource::Remote, true, None);
        assert_eq!(syncing.label, "Syncing…");
        assert_eq!(syncing.tone, StateTone::Busy);
        assert!(!syncing.clickable);
        assert!(!syncing.tooltip.contains("Click to refresh catalog"));

        let online = status_bar_catalog_pill(CatalogSource::Remote, false, None);
        assert_eq!(online.label, "Online");
        assert_eq!(online.tone, StateTone::Ok);
        assert!(online.clickable);
        assert!(online.tooltip.ends_with("Click to refresh catalog"));

        let offline_copy = status_bar_catalog_pill(CatalogSource::Cache, false, Some("timed out"));
        assert_eq!(offline_copy.label, "Offline copy");
        assert_eq!(offline_copy.tone, StateTone::Warn);
        assert!(offline_copy.clickable);
        assert!(offline_copy.tooltip.contains("timed out"));
        assert!(offline_copy.tooltip.ends_with("Click to refresh catalog"));

        let saved = status_bar_catalog_pill(CatalogSource::Cache, false, None);
        assert_eq!(saved.label, "Saved copy");
        assert_eq!(saved.tone, StateTone::Neutral);
        assert!(saved.clickable);
        assert!(saved.tooltip.ends_with("Click to refresh catalog"));

        let offline = status_bar_catalog_pill(CatalogSource::None, false, Some("dns failed"));
        assert_eq!(offline.label, "Offline");
        assert_eq!(offline.tone, StateTone::Danger);
        assert!(offline.clickable);
        assert!(offline.tooltip.contains("dns failed"));
        assert!(offline.tooltip.ends_with("Click to refresh catalog"));
    }
}
