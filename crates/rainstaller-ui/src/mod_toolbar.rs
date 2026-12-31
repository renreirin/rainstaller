use gpui_kit::{
    Anchor, App, Entity, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window,
    assets::IconName,
    component::{h_flex, input::InputState},
    div,
    prelude::FluentBuilder as _,
    px,
};

use crate::{
    controls::{self, Tone},
    game_header,
    menus::{FlyoutItem, MenuEntry},
    segmented,
    state::{AppModel, GameCounts, ModFilter, ModRoleFilter, ModStateFilter},
    theme,
    window::RainstallerWindow,
};

pub(crate) const FILTER_RESET_LABEL: &str = "Clear filters";
#[cfg(test)]
pub(crate) const TOOLBAR_WORST_INNER_WIDTH: f32 = 568.0;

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
        right_max_width: 460.0,
        search_min_width: if compact { 140.0 } else { 160.0 },
        search_max_width: 300.0,
    }
}

pub(crate) fn show_filter_reset_button(active_count: usize) -> bool {
    active_count > 0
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

pub(crate) fn filter_trigger_label(active_count: usize, compact: bool) -> String {
    if compact {
        if active_count == 0 {
            String::new()
        } else {
            active_count.to_string()
        }
    } else if active_count == 0 {
        "Filter".to_string()
    } else {
        format!("Filter ({active_count})")
    }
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
    let (filter, role_filter, state_filter, active_count) = {
        let app = app_entity.read(cx);
        (
            app.filter,
            app.role_filter,
            app.state_filter,
            app.active_mod_filter_count(),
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
    let menu_view = view;
    let menu_app = app_entity.clone();
    let trigger_label = filter_trigger_label(active_count, compact);
    let trigger_aria = filter_trigger_aria_label(role_filter, state_filter);
    let trigger_tip = filter_trigger_tooltip(role_filter, state_filter);
    let filter_trigger = controls::filter_menu_trigger(
        "mod-filter-trigger",
        trigger_label,
        Some(IconName::ListFilter),
        (!compact).then_some(IconName::ChevronDown),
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

    let show_reset = show_filter_reset_button(active_count);
    let filter_controls = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(layout.filter_group_gap))
        .child(filter_menu)
        .when(show_reset, |this| {
            let reset_focus = filter_trigger_focus.clone();
            this.child(
                controls::button(
                    "mod-filter-reset",
                    "",
                    Some(IconName::X),
                    Tone::Ghost,
                    false,
                    false,
                    &p,
                )
                .w(px(layout.reset_button_width))
                .accessibility_label(FILTER_RESET_LABEL)
                .tooltip(|window, cx| controls::tooltip(FILTER_RESET_LABEL, window, cx))
                .on_click(move |_, window, cx| {
                    reset_view.update(cx, |this, cx| {
                        this.reset_mod_filters_and_focus(&reset_focus, window, cx);
                    });
                }),
            )
        });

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
        assert_eq!(filter_trigger_label(1, false), "Filter (1)");
        assert_eq!(filter_trigger_label(2, false), "Filter (2)");
        assert_eq!(filter_trigger_label(0, true), "");
        assert_eq!(filter_trigger_label(1, true), "1");
        assert_eq!(filter_trigger_label(2, true), "2");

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
    fn filter_quick_reset_visibility_and_copy() {
        assert!(!show_filter_reset_button(0));
        assert!(show_filter_reset_button(1));
        assert!(show_filter_reset_button(2));
        assert_eq!(FILTER_RESET_LABEL, "Clear filters");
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

        let mut focus_restored = false;
        let cleared = activate_filter_quick_reset(&mut model, || {
            focus_restored = true;
        });

        assert!(cleared);
        assert!(focus_restored);
        assert_eq!(model.role_filter, ModRoleFilter::All);
        assert_eq!(model.state_filter, ModStateFilter::All);
        assert_eq!(model.active_mod_filter_count(), 0);
        // Preserves tab and search query.
        assert_eq!(model.filter, ModFilter::Installed);
        assert_eq!(model.search_query, "bep");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toolbar_width_budget_fits_single_row_at_568px_with_active_filters() {
        let compact = toolbar_layout(true);
        // Worst-case 3-digit counts in segmented switcher (`All (999)`, `Installed (999)`, `Updates (99)`),
        // compact active trigger `[icon 2]` (~54px), and ghost `×` reset button (`32px`).
        let worst_segmented_w = 292.0;
        let compact_trigger_w = 54.0;
        let filter_cluster_w =
            compact_trigger_w + compact.filter_group_gap + compact.reset_button_width;
        let min_row_w = worst_segmented_w
            + compact.outer_gap
            + filter_cluster_w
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
            - compact.controls_gap;
        assert!(
            remaining_search_w >= compact.search_min_width && remaining_search_w >= 140.0,
            "search input starved at 568px: {remaining_search_w}px"
        );

        // Wide layout (`content_width >= 840px`, inner >= 808px) keeps Filter (2) + × + 300px search.
        let wide = toolbar_layout(false);
        let wide_trigger_w = 116.0;
        let wide_right_needed = wide_trigger_w
            + wide.filter_group_gap
            + wide.reset_button_width
            + wide.controls_gap
            + wide.search_max_width;
        assert!(
            wide_right_needed <= wide.right_max_width,
            "wide right container {wide_right_needed}px exceeds max_w {}px",
            wide.right_max_width
        );
    }
}
