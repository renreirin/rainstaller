use gpui_kit::{
    Anchor, App, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::Button as BaseButton,
    component::{h_flex, input::InputState},
    div, px,
};

use rainstaller_core::{ModSort, ModSortDir};

use crate::{
    controls, game_header,
    menus::{FlyoutItem, MenuEntry},
    motion, segmented,
    state::{AppModel, GameCounts, ModFilter, ModRoleFilter, ModStateFilter},
    theme,
    window::RainstallerWindow,
};

pub(crate) const FILTER_RESET_LABEL: &str = "Clear filters";
pub(crate) const FILTER_RESET_ICON: IconName = IconName::Close;
#[cfg(test)]
pub(crate) const TOOLBAR_WORST_INNER_WIDTH: f32 = 568.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FilterClusterItem {
    QuickReset,
    FilterTrigger,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ToolbarLayout {
    pub outer_gap: f32,
    pub filter_group_gap: f32,
    pub controls_gap: f32,
    pub reset_button_width: f32,
    pub right_min_width: f32,
    pub right_max_width: f32,
    pub search_min_width: f32,
    pub search_max_width: f32,
}

pub(crate) fn toolbar_layout(compact: bool) -> ToolbarLayout {
    ToolbarLayout {
        outer_gap: if compact { 12.0 } else { 16.0 },
        filter_group_gap: 4.0,
        controls_gap: 8.0,
        reset_button_width: 32.0,
        right_min_width: 220.0,
        right_max_width: 544.0,
        search_min_width: if compact { 140.0 } else { 160.0 },
        search_max_width: 300.0,
    }
}

pub(crate) fn show_filter_reset_button(active_count: usize) -> bool {
    active_count > 0
}

pub(crate) fn filter_cluster_order(active_count: usize) -> &'static [FilterClusterItem] {
    if show_filter_reset_button(active_count) {
        &[
            FilterClusterItem::QuickReset,
            FilterClusterItem::FilterTrigger,
        ]
    } else {
        &[FilterClusterItem::FilterTrigger]
    }
}

pub(crate) fn activate_filter_quick_reset(
    model: &mut AppModel,
    restore_focus: impl FnOnce(),
) -> bool {
    let cleared = model.reset_mod_filters();
    if cleared {
        model.sync_focused_mod_for_active_game();
    }
    restore_focus();
    cleared
}

pub(crate) fn filter_trigger_label(_active_count: usize, compact: bool) -> &'static str {
    if compact { "" } else { "Filter" }
}

pub(crate) fn filter_trigger_aria_label(role: ModRoleFilter, state: ModStateFilter) -> String {
    let count = usize::from(role != ModRoleFilter::All) + usize::from(state != ModStateFilter::All);
    if count == 0 {
        "Filter mods".to_string()
    } else {
        format!("Filter mods ({count} active)")
    }
}

pub(crate) fn filter_trigger_tooltip(role: ModRoleFilter, state: ModStateFilter) -> String {
    match (role != ModRoleFilter::All, state != ModStateFilter::All) {
        (false, false) => "Filter mods".to_string(),
        (true, false) => format!("Filters: {}", role.label()),
        (false, true) => format!("Filters: {}", state.label()),
        (true, true) => format!("Filters: {}, {}", role.label(), state.label()),
    }
}

pub(crate) fn sort_trigger_label(compact: bool) -> &'static str {
    if compact { "" } else { "Sort" }
}

pub(crate) fn sort_trigger_icon(dir: ModSortDir) -> IconName {
    match dir {
        ModSortDir::Asc => IconName::SortAscending,
        ModSortDir::Desc => IconName::SortDescending,
    }
}

pub(crate) fn is_sort_active(sort: ModSort, dir: ModSortDir) -> bool {
    sort != ModSort::Default || dir != ModSortDir::Asc
}

pub(crate) fn mod_sort_label(sort: ModSort) -> &'static str {
    match sort {
        ModSort::Default => "Default",
        ModSort::Name => "Name",
        ModSort::Status => "Status",
        ModSort::Size => "Size",
    }
}

pub(crate) fn mod_sort_meta(sort: ModSort) -> &'static str {
    match sort {
        ModSort::Default => "Role",
        ModSort::Name => "A\u{2013}Z",
        ModSort::Status => "Priority",
        ModSort::Size => "Bytes",
    }
}

pub(crate) fn mod_sort_dir_label(dir: ModSortDir) -> &'static str {
    match dir {
        ModSortDir::Asc => "Ascending",
        ModSortDir::Desc => "Descending",
    }
}

pub(crate) fn sort_trigger_aria_label(sort: ModSort, dir: ModSortDir) -> String {
    format!(
        "Sort mods: {} ({})",
        mod_sort_label(sort),
        mod_sort_dir_label(dir)
    )
}

pub(crate) fn sort_trigger_tooltip(sort: ModSort, dir: ModSortDir) -> String {
    format!(
        "Sort: {} ({})",
        mod_sort_label(sort),
        mod_sort_dir_label(dir)
    )
}

pub fn render_mod_toolbar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    search_input: &Entity<InputState>,
    counts: GameCounts,
    content_width: f32,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let p = theme::shell_palette(cx);
    let compact = game_header::is_compact_header(content_width);
    let layout = toolbar_layout(compact);
    let (filter, role_filter, state_filter, active_count, mod_sort, mod_sort_dir) = {
        let app = app_entity.read(cx);
        (
            app.filter,
            app.role_filter,
            app.state_filter,
            app.active_mod_filter_count(),
            app.config.mod_sort,
            app.config.mod_sort_dir,
        )
    };
    let selected_index = match filter {
        ModFilter::All => 0,
        ModFilter::Installed => 1,
        ModFilter::Updates => 2,
    };

    let filter_trigger_focus = window
        .use_keyed_state("mod-filter-trigger-focus", cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        })
        .read(cx)
        .clone();

    let tab_view = view.clone();
    let reset_view = view.clone();
    let sort_view = view.clone();
    let menu_view = view;
    let menu_app = app_entity.clone();
    let sort_app = app_entity.clone();
    let trigger_label = filter_trigger_label(active_count, compact);
    let trigger_aria = filter_trigger_aria_label(role_filter, state_filter);
    let trigger_tip = filter_trigger_tooltip(role_filter, state_filter);
    let filter_trigger = controls::filter_menu_trigger_motion(
        "mod-filter-trigger",
        trigger_label,
        Some(IconName::ListFilter),
        (!compact).then_some(IconName::ChevronDown),
        "toolbar-filter",
        active_count > 0,
        &p,
    )
    .accessibility_label(trigger_aria)
    .tooltip(move |window, cx| controls::tooltip(trigger_tip.clone(), window, cx));

    let filter_menu = controls::menu_button_with_focus(
        "mod-filter-menu",
        filter_trigger,
        filter_trigger_focus.clone(),
        false,
        Anchor::TopRight,
        move |_, cx| {
            let (tab, cur_role, cur_state, has_active, facet_counts) = {
                let app = menu_app.read(cx);
                let fc = app
                    .active_game()
                    .map(|g| app.facet_counts(&g.id))
                    .unwrap_or_default();
                (
                    app.filter,
                    app.role_filter,
                    app.state_filter,
                    app.has_active_mod_filters(),
                    fc,
                )
            };

            let role_entry = |target: ModRoleFilter, count: usize| {
                let v = menu_view.clone();
                FlyoutItem::Action(
                    MenuEntry::new(target.label())
                        .checked(cur_role == target)
                        .meta(count.to_string())
                        .keep_open(true)
                        .on_click(move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.set_role_filter(target, cx);
                            });
                        }),
                )
            };

            let state_entry = |target: ModStateFilter, count: usize, disabled: bool| {
                let v = menu_view.clone();
                FlyoutItem::Action(
                    MenuEntry::new(target.label())
                        .checked(cur_state == target)
                        .meta(count.to_string())
                        .disabled(disabled)
                        .keep_open(true)
                        .on_click(move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.set_state_filter(target, cx);
                            });
                        }),
                )
            };

            let mut items = vec![
                FlyoutItem::Section("TYPE".into()),
                role_entry(ModRoleFilter::All, facet_counts.all_types),
                role_entry(ModRoleFilter::ModsOnly, facet_counts.mods_only),
                role_entry(
                    ModRoleFilter::LibrariesAndFrameworks,
                    facet_counts.libraries_and_frameworks,
                ),
                FlyoutItem::Separator,
                FlyoutItem::Section("STATE".into()),
                state_entry(ModStateFilter::All, facet_counts.all_states, false),
                state_entry(ModStateFilter::Enabled, facet_counts.enabled, false),
                state_entry(ModStateFilter::Disabled, facet_counts.disabled, false),
                state_entry(
                    ModStateFilter::NotInstalled,
                    facet_counts.not_installed,
                    tab != ModFilter::All,
                ),
                state_entry(
                    ModStateFilter::NeedsAttention,
                    facet_counts.needs_attention,
                    facet_counts.needs_attention == 0
                        && cur_state != ModStateFilter::NeedsAttention,
                ),
            ];
            if has_active {
                let v = menu_view.clone();
                items.push(FlyoutItem::Separator);
                items.push(FlyoutItem::Action(
                    MenuEntry::new("Reset filters")
                        .icon(IconName::RotateCcw)
                        .on_click(move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.reset_mod_filters(cx);
                            });
                        }),
                ));
            }
            items
        },
    );

    let sort_label = sort_trigger_label(compact);
    let sort_aria = sort_trigger_aria_label(mod_sort, mod_sort_dir);
    let sort_tip = sort_trigger_tooltip(mod_sort, mod_sort_dir);
    let sort_trigger = controls::filter_menu_trigger_motion(
        "mod-sort-trigger",
        sort_label,
        Some(sort_trigger_icon(mod_sort_dir)),
        (!compact).then_some(IconName::ChevronDown),
        "toolbar-sort",
        is_sort_active(mod_sort, mod_sort_dir),
        &p,
    )
    .accessibility_label(sort_aria)
    .tooltip(move |window, cx| controls::tooltip(sort_tip.clone(), window, cx));

    let sort_menu = controls::menu_button(
        "mod-sort-menu",
        sort_trigger,
        false,
        Anchor::TopRight,
        move |_, cx| {
            let (cur_sort, cur_dir) = {
                let app = sort_app.read(cx);
                (app.config.mod_sort, app.config.mod_sort_dir)
            };

            let sort_entry = |target: ModSort| {
                let v = sort_view.clone();
                FlyoutItem::Action(
                    MenuEntry::new(mod_sort_label(target))
                        .checked(cur_sort == target)
                        .meta(mod_sort_meta(target))
                        .keep_open(true)
                        .on_click(move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.set_mod_sort(target, cx);
                            });
                        }),
                )
            };

            let dir_entry = |target: ModSortDir| {
                let v = sort_view.clone();
                FlyoutItem::Action(
                    MenuEntry::new(mod_sort_dir_label(target))
                        .icon(sort_trigger_icon(target))
                        .checked(cur_dir == target)
                        .keep_open(true)
                        .on_click(move |_, cx| {
                            v.update(cx, |this, cx| {
                                this.set_mod_sort_dir(target, cx);
                            });
                        }),
                )
            };

            vec![
                FlyoutItem::Section("SORT BY".into()),
                sort_entry(ModSort::Default),
                sort_entry(ModSort::Name),
                sort_entry(ModSort::Status),
                sort_entry(ModSort::Size),
                FlyoutItem::Separator,
                FlyoutItem::Section("ORDER".into()),
                dir_entry(ModSortDir::Asc),
                dir_entry(ModSortDir::Desc),
            ]
        },
    );

    let mut filter_menu = Some(filter_menu);
    let mut reset_view = Some(reset_view);
    let mut filter_controls = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(layout.filter_group_gap));
    for item in filter_cluster_order(active_count) {
        match item {
            FilterClusterItem::QuickReset => {
                if let Some(rv) = reset_view.take() {
                    let reset_focus = filter_trigger_focus.clone();
                    let hover = p.hover;
                    let press = p.press;
                    let ink = p.ink;
                    let muted = p.muted;
                    let accent = p.accent;
                    let reset_icon = motion::icon::moving_icon(
                        "toolbar-filter-reset",
                        FILTER_RESET_ICON,
                        px(12.0),
                        cx,
                    );
                    filter_controls = filter_controls.child(
                        BaseButton::new("mod-filter-reset")
                            .relative()
                            .w(px(layout.reset_button_width))
                            .h(px(32.0))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded(theme::RADIUS_CONTROL)
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover).text_color(ink))
                            .active(move |s| s.bg(press).text_color(muted))
                            .focus_visible(move |s| {
                                s.text_color(ink).shadow(controls::focus_ring(accent))
                            })
                            .accessibility_label(FILTER_RESET_LABEL)
                            .tooltip(|window, cx| controls::tooltip(FILTER_RESET_LABEL, window, cx))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                rv.update(cx, |this, cx| {
                                    this.reset_mod_filters_and_focus(&reset_focus, window, cx);
                                });
                            })
                            .child(reset_icon)
                            .child(motion::icon::icon_probe("toolbar-filter-reset")),
                    );
                }
            }
            FilterClusterItem::FilterTrigger => {
                if let Some(menu) = filter_menu.take() {
                    filter_controls = filter_controls.child(menu);
                }
            }
        }
    }

    h_flex()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .pb(px(10.0))
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_x(px(layout.outer_gap))
        .gap_y_2()
        .child(div().flex_shrink_0().child(segmented::segmented_switcher(
            "mod-filter",
            [
                format!("All ({})", counts.all),
                format!("Installed ({})", counts.installed),
                format!("Updates ({})", counts.updates),
            ],
            selected_index,
            move |ix, _, cx| {
                let next = match ix {
                    1 => ModFilter::Installed,
                    2 => ModFilter::Updates,
                    _ => ModFilter::All,
                };
                tab_view.update(cx, |this, cx| {
                    this.set_filter(next, cx);
                });
            },
            window,
            cx,
        )))
        .child(
            h_flex()
                .flex_1()
                .min_w(px(layout.right_min_width))
                .max_w(px(layout.right_max_width))
                .justify_end()
                .items_center()
                .gap(px(layout.controls_gap))
                .child(filter_controls)
                .child(sort_menu)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(layout.search_min_width))
                        .max_w(px(layout.search_max_width))
                        .child(controls::search_field(search_input, window, cx)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ModRoleFilter, ModStateFilter};

    #[test]
    fn filter_trigger_labels_and_accessibility_cover_wide_and_compact() {
        assert_eq!(filter_trigger_label(0, false), "Filter");
        assert_eq!(filter_trigger_label(1, false), "Filter");
        assert_eq!(filter_trigger_label(2, false), "Filter");
        assert_eq!(filter_trigger_label(0, true), "");
        assert_eq!(filter_trigger_label(1, true), "");
        assert_eq!(filter_trigger_label(2, true), "");

        assert_eq!(
            filter_trigger_aria_label(ModRoleFilter::All, ModStateFilter::All),
            "Filter mods"
        );
        assert_eq!(
            filter_trigger_aria_label(ModRoleFilter::ModsOnly, ModStateFilter::All),
            "Filter mods (1 active)"
        );
        assert_eq!(
            filter_trigger_tooltip(ModRoleFilter::All, ModStateFilter::All),
            "Filter mods"
        );
        assert_eq!(
            filter_trigger_tooltip(ModRoleFilter::ModsOnly, ModStateFilter::NeedsAttention),
            "Filters: Mods only, Needs attention"
        );
    }

    #[test]
    fn filter_quick_reset_visibility_order_and_copy() {
        assert!(!show_filter_reset_button(0));
        assert!(show_filter_reset_button(1));
        assert!(show_filter_reset_button(2));
        assert_eq!(filter_cluster_order(0), &[FilterClusterItem::FilterTrigger]);
        assert_eq!(
            filter_cluster_order(1),
            &[
                FilterClusterItem::QuickReset,
                FilterClusterItem::FilterTrigger
            ]
        );
        assert_eq!(
            filter_cluster_order(2),
            &[
                FilterClusterItem::QuickReset,
                FilterClusterItem::FilterTrigger
            ]
        );
        assert_eq!(FILTER_RESET_LABEL, "Clear filters");
    }

    #[test]
    fn filter_reset_icon_resolves_in_app_assets() {
        use gpui_kit::AssetSource as _;
        let path = FILTER_RESET_ICON.path();
        let bytes = crate::AppAssets
            .load(path.as_ref())
            .expect("load filter reset icon")
            .unwrap_or_else(|| panic!("missing filter reset icon asset: {path}"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("<svg"),
            "filter reset icon asset is not svg: {path}"
        );
    }

    #[test]
    fn filter_quick_reset_clears_facets_and_returns_focus_to_filter_trigger() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-ui-toolbar-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let engine = rainstaller_core::CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut model = AppModel::new(engine);
        model.filter = ModFilter::Installed;
        model.search_query = "bep".to_string();
        model.role_filter = ModRoleFilter::ModsOnly;
        model.state_filter = ModStateFilter::Enabled;
        model.config.mod_sort = rainstaller_core::ModSort::Size;
        model.config.mod_sort_dir = rainstaller_core::ModSortDir::Desc;

        let mut focus_restored = false;
        let cleared = activate_filter_quick_reset(&mut model, || {
            focus_restored = true;
        });

        assert!(cleared);
        assert!(focus_restored);
        assert_eq!(model.role_filter, ModRoleFilter::All);
        assert_eq!(model.state_filter, ModStateFilter::All);
        assert_eq!(model.active_mod_filter_count(), 0);
        // Preserves tab, search query, and persisted sort preference.
        assert_eq!(model.filter, ModFilter::Installed);
        assert_eq!(model.search_query, "bep");
        assert_eq!(model.config.mod_sort, rainstaller_core::ModSort::Size);
        assert_eq!(
            model.config.mod_sort_dir,
            rainstaller_core::ModSortDir::Desc
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sort_trigger_labels_icons_active_state_and_accessibility() {
        use rainstaller_core::{ModSort, ModSortDir};

        assert_eq!(sort_trigger_label(false), "Sort");
        assert_eq!(sort_trigger_label(true), "");

        assert_eq!(sort_trigger_icon(ModSortDir::Asc), IconName::SortAscending);
        assert_eq!(
            sort_trigger_icon(ModSortDir::Desc),
            IconName::SortDescending
        );

        assert!(!is_sort_active(ModSort::Default, ModSortDir::Asc));
        assert!(is_sort_active(ModSort::Default, ModSortDir::Desc));
        assert!(is_sort_active(ModSort::Name, ModSortDir::Asc));
        assert!(is_sort_active(ModSort::Size, ModSortDir::Desc));

        assert_eq!(mod_sort_meta(ModSort::Default), "Role");
        assert_eq!(mod_sort_meta(ModSort::Name), "A\u{2013}Z");
        assert_eq!(mod_sort_meta(ModSort::Status), "Priority");
        assert_eq!(mod_sort_meta(ModSort::Size), "Bytes");

        assert_eq!(
            sort_trigger_aria_label(ModSort::Default, ModSortDir::Asc),
            "Sort mods: Default (Ascending)"
        );
        assert_eq!(
            sort_trigger_tooltip(ModSort::Size, ModSortDir::Desc),
            "Sort: Size (Descending)"
        );
    }

    #[test]
    fn toolbar_width_budget_fits_single_row_at_568px_with_active_filters() {
        let compact = toolbar_layout(true);
        // Worst-case 3-digit counts in segmented switcher (`All (999)`, `Installed (999)`, `Updates (99)`),
        // compact icon-only Filter + Sort triggers (`32px` each), and ghost `×` reset button (`32px`).
        let worst_segmented_w = 292.0;
        let compact_trigger_w = 32.0;
        let compact_sort_w = 32.0;
        let filter_cluster_w =
            compact.reset_button_width + compact.filter_group_gap + compact_trigger_w;
        let min_row_w = worst_segmented_w
            + compact.outer_gap
            + filter_cluster_w
            + compact.controls_gap
            + compact_sort_w
            + compact.controls_gap
            + compact.search_min_width;
        assert!(
            min_row_w <= TOOLBAR_WORST_INNER_WIDTH,
            "compact toolbar min width {min_row_w}px exceeds {TOOLBAR_WORST_INNER_WIDTH}px"
        );
        let remaining_search_w = TOOLBAR_WORST_INNER_WIDTH
            - worst_segmented_w
            - compact.outer_gap
            - filter_cluster_w
            - compact.controls_gap
            - compact_sort_w
            - compact.controls_gap;
        assert!(
            remaining_search_w >= compact.search_min_width && remaining_search_w >= 140.0,
            "search input starved at 568px: {remaining_search_w}px"
        );

        // Wide layout (`content_width >= 840px`, inner >= 808px) keeps `[×] [Filter ▾] [Sort ▾] [Search 300px]`
        // inside `right_max_width` (`544px`) so toggling `×` or changing sort never shifts controls.
        let wide = toolbar_layout(false);
        assert_eq!(wide.right_max_width, 544.0);
        let wide_trigger_w = 96.0;
        let wide_sort_w = 96.0;
        let wide_right_needed = wide.reset_button_width
            + wide.filter_group_gap
            + wide_trigger_w
            + wide.controls_gap
            + wide_sort_w
            + wide.controls_gap
            + wide.search_max_width;
        assert!(
            wide_right_needed <= wide.right_max_width,
            "wide right container {wide_right_needed}px exceeds max_w {}px",
            wide.right_max_width
        );
    }
}
