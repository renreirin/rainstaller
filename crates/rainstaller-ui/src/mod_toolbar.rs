use gpui_kit::{
    Anchor, App, Entity, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window,
    assets::IconName,
    component::{h_flex, input::InputState},
    div, px,
};

use crate::{
    controls, game_header,
    menus::{FlyoutItem, MenuEntry},
    segmented,
    state::{AppModel, GameCounts, ModFilter, ModRoleFilter, ModStateFilter},
    theme,
    window::RainstallerWindow,
};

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

    let tab_view = view.clone();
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

    let filter_menu = controls::menu_button(
        "mod-filter-menu",
        filter_trigger,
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

    h_flex()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .pb(px(10.0))
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_x_4()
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
                .min_w(px(220.0))
                .max_w(px(410.0))
                .justify_end()
                .items_center()
                .gap_2()
                .child(filter_menu)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.0))
                        .max_w(px(300.0))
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
}
