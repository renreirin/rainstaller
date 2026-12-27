use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    App, Bounds, BoxShadow, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    base::{ElementExt as _, Tab, Tabs, motion::transition},
    canvas, div, hsla, point,
    prelude::FluentBuilder as _,
    px,
};

use crate::theme;

const GEOM_EPS: f32 = 0.5;

#[derive(Default)]
struct SegmentState {
    track: Option<Bounds<Pixels>>,
    items: Vec<Option<Bounds<Pixels>>>,
    last_selected: usize,
    last_target: Option<(f32, f32)>,
    epoch: u64,
}

impl SegmentState {
    fn geometry_for(&self, index: usize) -> Option<(f32, f32)> {
        let track = self.track?;
        let item = (*self.items.get(index)?)?;
        Some((
            f32::from(item.left() - track.left()),
            f32::from(item.size.width),
        ))
    }

    fn record_track(&mut self, bounds: Bounds<Pixels>) -> bool {
        let changed = self.track.is_none_or(|old| bounds_differ(old, bounds));
        if changed {
            self.track = Some(bounds);
        }
        changed
    }

    fn record_item(&mut self, index: usize, bounds: Bounds<Pixels>) -> bool {
        if self.items.len() <= index {
            self.items.resize(index + 1, None);
        }
        let changed = self.items[index].is_none_or(|old| bounds_differ(old, bounds));
        if changed {
            self.items[index] = Some(bounds);
        }
        changed
    }

    fn resolve_target(&mut self, selected: usize, geometry: Option<(f32, f32)>) -> u64 {
        if let Some((x, w)) = geometry {
            if let Some((prev_x, prev_w)) = self.last_target {
                let shifted = (prev_x - x).abs() > GEOM_EPS || (prev_w - w).abs() > GEOM_EPS;
                if self.last_selected == selected && shifted {
                    // Counts or container width changed while selection stayed put: snap instead of sliding.
                    self.epoch = self.epoch.wrapping_add(1);
                }
            }
            self.last_selected = selected;
            self.last_target = Some((x, w));
        } else {
            self.last_selected = selected;
        }
        self.epoch
    }
}

fn bounds_differ(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    f32::from(a.left() - b.left()).abs() > GEOM_EPS
        || f32::from(a.top() - b.top()).abs() > GEOM_EPS
        || f32::from(a.size.width - b.size.width).abs() > GEOM_EPS
        || f32::from(a.size.height - b.size.height).abs() > GEOM_EPS
}

/// Argus sliding segmented switcher: `layer` track (`6px`), 1px `stroke`, and raised
/// `control_checked` pill that glides over `250ms` on `theme::ease_move`.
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
    let p = theme::shell_palette(cx);

    let state = window
        .use_keyed_state(SharedString::from(format!("seg-state-{id}")), cx, |_, _| {
            Rc::new(RefCell::new(SegmentState::default()))
        })
        .read(cx)
        .clone();

    let (geometry, epoch) = {
        let mut s = state.borrow_mut();
        s.items.truncate(count);
        let geom = s.geometry_for(selected_index);
        let epoch = s.resolve_target(selected_index, geom);
        (geom, epoch)
    };

    let pill = geometry.map(|(target_x, target_w)| {
        let key = SharedString::from(format!("{id}-pill-{epoch}"));
        let policy = theme::transition_slow();
        let pill_x = transition((key.clone(), "x"), target_x, policy.clone(), window, cx);
        let pill_w = transition((key, "w"), target_w, policy, window, cx);
        div()
            .absolute()
            .top(px(1.0))
            .bottom(px(1.0))
            .left(px(pill_x - 1.0))
            .w(px(pill_w + 2.0))
            .rounded(theme::RADIUS_SEGMENT_PILL)
            .border_1()
            .border_color(p.stroke)
            .child(
                div()
                    .size_full()
                    .rounded(theme::RADIUS_SEGMENT_ITEM)
                    .bg(p.control_checked),
            )
            .when(p.control_checked.a >= 1.0, |pill| {
                pill.shadow(vec![BoxShadow {
                    color: hsla(0.0, 0.0, 0.0, 0.08),
                    offset: point(px(0.0), px(1.0)),
                    blur_radius: px(2.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
    });

    let track_state = state.clone();
    Tabs::new(id)
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(theme::RADIUS_SEGMENT_TRACK)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        // Track padding box: the frame the sliding pill is placed in.
        .child(
            canvas(
                move |bounds, window, _| {
                    if track_state.borrow_mut().record_track(bounds) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .when_some(pill, |track, pill| track.child(pill))
        .children(labels.into_iter().enumerate().map(|(ix, label)| {
            let chosen = ix == selected_index;
            let on_select = on_select.clone();
            let item_state = state.clone();
            let hover = p.hover;
            let press = p.press;
            let ink = p.ink;
            let accent = p.accent;

            Tab::new((id, ix))
                .selected(chosen)
                .set_position(ix + 1, count)
                .accessibility_label(label.clone())
                .relative()
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::RADIUS_SEGMENT_ITEM)
                .text_size(px(13.0))
                .font_weight(if chosen {
                    theme::LABEL_WEIGHT
                } else {
                    gpui_kit::FontWeight::NORMAL
                })
                .whitespace_nowrap()
                .text_color(if chosen { p.ink } else { p.muted })
                .cursor_pointer()
                // Frame-0 fallback before first layout measures pill bounds.
                .when(chosen && geometry.is_none(), |b| b.bg(p.control_checked))
                .hover(move |s| {
                    if chosen {
                        s
                    } else {
                        s.bg(hover).text_color(ink)
                    }
                })
                .active(move |s| if chosen { s } else { s.bg(press) })
                .focus_visible(move |s| {
                    s.shadow(vec![BoxShadow {
                        color: accent,
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(2.0),
                        inset: true,
                    }])
                })
                .role(gpui_kit::Role::Tab)
                .on_prepaint(move |bounds, window, _| {
                    if item_state.borrow_mut().record_item(ix, bounds) {
                        window.refresh();
                    }
                })
                .on_click(move |_, window, cx| on_select(ix, window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id(ElementId::NamedInteger(id.into(), ix as u64))
                        .child(label),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: gpui_kit::size(px(w), px(h)),
        }
    }

    #[test]
    fn segment_state_slides_on_selection_change_and_snaps_on_resize() {
        let mut s = SegmentState::default();
        assert!(s.record_track(rect(10.0, 10.0, 200.0, 26.0)));
        assert!(!s.record_track(rect(10.2, 10.1, 200.1, 26.0)));
        assert!(s.record_item(0, rect(10.0, 10.0, 60.0, 26.0)));
        assert!(s.record_item(1, rect(72.0, 10.0, 80.0, 26.0)));

        let g0 = s.geometry_for(0);
        assert_eq!(g0, Some((0.0, 60.0)));
        let e0 = s.resolve_target(0, g0);

        // Selection change keeps epoch so pill slides.
        let g1 = s.geometry_for(1);
        assert_eq!(g1, Some((62.0, 80.0)));
        assert_eq!(s.resolve_target(1, g1), e0);

        // Same selection with shifted width bumps epoch so pill snaps.
        assert!(s.record_item(1, rect(72.0, 10.0, 96.0, 26.0)));
        let g1_resized = s.geometry_for(1);
        assert_ne!(s.resolve_target(1, g1_resized), e0);
    }
}
