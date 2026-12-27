use gpui_kit::{
    App, Entity, IntoElement, ParentElement as _, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        tab::{Tab, TabBar},
    },
    div,
    prelude::FluentBuilder as _,
    px,
};

use crate::{
    state::{AppModel, GameCounts, ModFilter},
    window::RainstallerWindow,
};

pub fn render_mod_toolbar(
    view: Entity<RainstallerWindow>,
    app: &AppModel,
    search_input: &Entity<InputState>,
    counts: GameCounts,
    cx: &App,
) -> impl IntoElement + use<> {
    let selected_index = match app.filter {
        ModFilter::All => 0,
        ModFilter::Installed => 1,
        ModFilter::Updates => 2,
    };
    let search_empty = app.search_query.is_empty();
    let muted_fg = cx.theme().muted_foreground;

    h_flex()
        .w_full()
        .min_w_0()
        .px_6()
        .pt_1()
        .pb_4()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_x_3()
        .gap_y_2()
        .child(
            div().flex_shrink_0().child(
                TabBar::new("mod-filter")
                    .segmented()
                    .selected_index(selected_index)
                    .child(Tab::new().label(format!("All ({})", counts.all)))
                    .child(Tab::new().label(format!("Installed ({})", counts.installed)))
                    .child(Tab::new().label(format!("Updates ({})", counts.updates)))
                    .on_click(move |ix, _, cx| {
                        let next = match *ix {
                            1 => ModFilter::Installed,
                            2 => ModFilter::Updates,
                            _ => ModFilter::All,
                        };
                        view.update(cx, |this, cx| {
                            this.set_filter(next, cx);
                        });
                    }),
            ),
        )
        .child(
            div().flex_1().min_w(px(150.0)).max_w(px(260.0)).child(
                Input::new(search_input)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).xsmall().text_color(muted_fg))
                    .when(search_empty, |input| {
                        input.suffix(Kbd::label("/").outline())
                    }),
            ),
        )
}
