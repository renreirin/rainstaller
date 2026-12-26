use gpui_kit::{
    App, Entity, IntoElement, ParentElement as _, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        tab::{Tab, TabBar},
    },
    div, prelude::FluentBuilder as _,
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
) -> impl IntoElement {
    let selected_index = match app.filter {
        ModFilter::All => 0,
        ModFilter::Installed => 1,
        ModFilter::Updates => 2,
    };
    let search_empty = app.search_query.is_empty();
    let muted_fg = cx.theme().muted_foreground;
    let border_color = cx.theme().border;

    h_flex()
        .px_5()
        .py_2p5()
        .justify_between()
        .items_center()
        .gap_4()
        .border_b_1()
        .border_color(border_color)
        .child(
            TabBar::new("mod-filter")
                .segmented()
                .small()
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
        )
        .child(
            div().w_64().flex_shrink_0().child(
                Input::new(search_input)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).xsmall().text_color(muted_fg))
                    .when(search_empty, |input| input.suffix(Kbd::label("/").outline())),
            ),
        )
}
