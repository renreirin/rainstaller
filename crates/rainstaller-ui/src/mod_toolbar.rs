use gpui_kit::{
    App, Entity, IntoElement, ParentElement as _, Styled as _, Window,
    component::{h_flex, input::InputState},
    div, px,
};

use crate::{
    controls, segmented,
    state::{AppModel, GameCounts, ModFilter},
    window::RainstallerWindow,
};

pub fn render_mod_toolbar(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    search_input: &Entity<InputState>,
    counts: GameCounts,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let filter = app_entity.read(cx).filter;
    let selected_index = match filter {
        ModFilter::All => 0,
        ModFilter::Installed => 1,
        ModFilter::Updates => 2,
    };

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
                view.update(cx, |this, cx| {
                    this.set_filter(next, cx);
                });
            },
            window,
            cx,
        )))
        .child(
            div()
                .flex_1()
                .min_w(px(180.0))
                .max_w(px(300.0))
                .child(controls::search_field(search_input, window, cx)),
        )
}
