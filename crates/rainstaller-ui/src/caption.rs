//! Fluent 2 48px title bar row and custom 46x32 Windows caption buttons.
//!
//! Minimize, maximize/restore, and close declare native `WindowControlArea`
//! hit-test regions so the platform window handles system clicks and drag
//! regions directly.

use gpui_kit::{
    App, Div, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Role, Stateful, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
    assets::IconName,
    component::{ActiveTheme as _, GlobalState, Icon, Sizable as _},
    deferred, div, px,
};

pub const TITLE_BAR_HEIGHT: Pixels = px(48.0);
pub const CAPTION_BUTTON_WIDTH: Pixels = px(46.0);
pub const CAPTION_BUTTON_HEIGHT: Pixels = px(32.0);

/// Build the 48px title bar: `content` drags the window on the left, and the
/// right column places the 46x32 caption strip flush at the top-right with a
/// drag filler beneath it.
pub fn title_row(content: impl IntoElement, window: &Window, cx: &App) -> Stateful<Div> {
    drags_window(div().id("title-bar"))
        .w_full()
        .h(TITLE_BAR_HEIGHT)
        .flex_shrink_0()
        .flex()
        .flex_row()
        .child(
            div()
                .h_full()
                .w_0()
                .flex_grow(1.0)
                .min_w_0()
                .window_control_area(WindowControlArea::Drag)
                .child(content),
        )
        .child(
            div()
                .h_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(deferred(
                    div()
                        .flex()
                        .h(CAPTION_BUTTON_HEIGHT)
                        .children(window_buttons(window, cx)),
                ))
                .child(
                    div()
                        .w_full()
                        .flex_grow(1.0)
                        .window_control_area(WindowControlArea::Drag),
                ),
        )
}

type CaptionColors = (Hsla, Hsla, Hsla);

fn plain_colors(cx: &App) -> CaptionColors {
    let theme = cx.theme();
    (
        theme.secondary_hover,
        theme.secondary_active,
        theme.secondary_foreground,
    )
}

fn close_colors(cx: &App) -> CaptionColors {
    let theme = cx.theme();
    (theme.danger, theme.danger_active, theme.danger_foreground)
}

fn max_button_spec(is_maximized: bool) -> (&'static str, IconName, &'static str) {
    if is_maximized {
        ("restore", IconName::WindowRestore, "Restore")
    } else {
        ("maximize", IconName::WindowMaximize, "Maximize")
    }
}

fn caption_button(
    id: &'static str,
    label: &'static str,
    (hover, press, hover_ink): CaptionColors,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .relative()
        .flex_shrink_0()
        .w(CAPTION_BUTTON_WIDTH)
        .h(CAPTION_BUTTON_HEIGHT)
        .flex()
        .items_center()
        .justify_center()
        .text_color(cx.theme().foreground)
        .hover(move |s| s.bg(hover).text_color(hover_ink))
        .active(move |s| s.bg(press).text_color(hover_ink))
}

fn window_buttons(window: &Window, cx: &App) -> [Stateful<Div>; 3] {
    let native = |id, label, area, glyph: IconName, colors| {
        caption_button(id, label, colors, cx)
            .window_control_area(area)
            .child(Icon::new(glyph).small())
    };
    let (max_id, max_glyph, max_label) = max_button_spec(window.is_maximized());
    [
        native(
            "minimize",
            "Minimize",
            WindowControlArea::Min,
            IconName::WindowMinimize,
            plain_colors(cx),
        ),
        native(
            max_id,
            max_label,
            WindowControlArea::Max,
            max_glyph,
            plain_colors(cx),
        ),
        native(
            "close",
            "Close",
            WindowControlArea::Close,
            IconName::WindowClose,
            close_colors(cx),
        ),
    ]
}

/// Suppress text selection when dragging from the title bar so Windows move
/// loops cannot leave an active selection following the pointer.
fn drags_window(row: Stateful<Div>) -> Stateful<Div> {
    row.on_mouse_down(MouseButton::Left, |_, _, cx| {
        GlobalState::suppress_text_selection(cx);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bar_and_caption_metrics_match_fluent_spec() {
        assert_eq!(TITLE_BAR_HEIGHT, px(48.0));
        assert_eq!(CAPTION_BUTTON_WIDTH, px(46.0));
        assert_eq!(CAPTION_BUTTON_HEIGHT, px(32.0));
    }

    #[test]
    fn max_button_spec_switches_between_maximize_and_restore() {
        assert_eq!(
            max_button_spec(false),
            ("maximize", IconName::WindowMaximize, "Maximize")
        );
        assert_eq!(
            max_button_spec(true),
            ("restore", IconName::WindowRestore, "Restore")
        );
    }
}
