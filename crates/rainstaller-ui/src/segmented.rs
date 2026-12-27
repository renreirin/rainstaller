use std::rc::Rc;

use gpui_kit::{
    App, BoxShadow, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Rgba, SharedString, Styled as _, Window,
    base::{Tab, Tabs, transition},
    component::ActiveTheme as _,
    point, px,
};

use crate::theme;

fn lerp_hsla(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let a = from.to_rgb();
    let b = to.to_rgb();
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

pub fn segmented_switcher<I, S, F>(
    id: &'static str,
    options: I,
    selected_index: usize,
    on_select: F,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement
where
    I: IntoIterator<Item = S>,
    S: Into<SharedString>,
    F: Fn(usize, &mut Window, &mut App) + 'static,
{
    let labels: Vec<SharedString> = options.into_iter().map(Into::into).collect();
    let count = labels.len();
    let on_select = Rc::new(on_select);

    let palette = theme::shell_palette(cx);
    let fast = theme::fast_transition(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let ring = cx.theme().ring;
    let active_bg = palette.segmented_active_bg;
    let active_border = palette.segmented_active_border;
    let hover_bg = palette.segmented_hover_bg;

    Tabs::new(id)
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(theme::RADIUS_SEGMENT_TRACK)
        .bg(palette.segmented_track_bg)
        .border_1()
        .border_color(palette.segmented_track_border)
        .children(labels.into_iter().enumerate().map(|(ix, label)| {
            let is_selected = ix == selected_index;
            let active_t = transition(
                (SharedString::from(format!("{id}-active-{ix}")), "seg"),
                if is_selected { 1.0_f32 } else { 0.0_f32 },
                fast.clone(),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            let seg_bg = Hsla {
                a: active_bg.a * active_t,
                ..active_bg
            };
            let seg_border = Hsla {
                a: active_border.a * active_t,
                ..active_border
            };
            let seg_fg = lerp_hsla(muted_fg, fg, active_t);
            let on_select = on_select.clone();

            Tab::new((id, ix))
                .selected(is_selected)
                .set_position(ix + 1, count)
                .accessibility_label(label.clone())
                .h(px(26.0))
                .px_3()
                .rounded(theme::RADIUS_SEGMENT_ITEM)
                .border_1()
                .border_color(seg_border)
                .bg(seg_bg)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(seg_fg)
                .cursor_pointer()
                // Always register hover so GPUI clears cached hover state on unselect.
                .hover(move |style| {
                    if is_selected {
                        style
                    } else {
                        style.bg(hover_bg).text_color(fg)
                    }
                })
                .focus_visible(move |style| {
                    style.shadow(vec![BoxShadow {
                        color: ring,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(2.),
                        inset: true,
                    }])
                })
                .on_click(move |_, window, cx| on_select(ix, window, cx))
                .child(label)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::rgba;

    #[test]
    fn lerp_hsla_interpolates_endpoints_and_midpoint() {
        let from: Hsla = rgba(0x0000_0000).into();
        let to: Hsla = rgba(0xffff_ffff).into();

        assert_eq!(lerp_hsla(from, to, 0.0).to_rgb(), from.to_rgb());
        assert_eq!(lerp_hsla(from, to, 1.0).to_rgb(), to.to_rgb());

        let mid = lerp_hsla(from, to, 0.5).to_rgb();
        assert!((mid.r - 0.5).abs() < 0.01);
        assert!((mid.g - 0.5).abs() < 0.01);
        assert!((mid.b - 0.5).abs() < 0.01);
        assert!((mid.a - 0.5).abs() < 0.01);
    }
}
