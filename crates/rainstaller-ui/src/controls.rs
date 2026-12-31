use std::{rc::Rc, time::Duration};

use gpui_kit::{
    Anchor, Animation, AnimationExt as _, AnyElement, AnyView, App, AppContext as _, BoxShadow,
    DismissEvent, Div, ElementId, Entity, FocusHandle, Focusable as _, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, PathBuilder, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, RoleOverride, motion::transition},
    canvas,
    component::{
        Icon, WindowExt as _,
        dialog::{Dialog, DialogEntrance},
        input::{Input, InputState},
        popover::Popover,
        tooltip::Tooltip,
    },
    div, hsla, point,
    prelude::FluentBuilder as _,
    px, relative,
};

use crate::{
    menus::{FlyoutItem, FlyoutMenu},
    motion,
    theme::{self, ShellPalette},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Accent,
    Danger,
    Ghost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTone {
    Ok,
    Warn,
    Danger,
    Busy,
    Neutral,
}

/// Lighten by 8% for Fluent 2 accent/danger hover.
pub fn brighter(color: Hsla) -> Hsla {
    Hsla {
        l: (color.l * 1.08).min(1.0),
        ..color
    }
}

/// Stronger 1px bottom edge overlaid on a Fluent control's stroke (`relative` parent required).
pub fn control_edge(p: &ShellPalette) -> Div {
    div()
        .absolute()
        .left(px(3.0))
        .right(px(3.0))
        .bottom(px(-1.0))
        .h(px(1.0))
        .bg(p.control_edge)
}

/// Accent bottom bar of a Fluent text/search box (`relative` wrapper required).
fn accent_edge(color: Hsla, height: Pixels) -> Div {
    div()
        .absolute()
        .left(px(3.0))
        .right(px(3.0))
        .bottom_0()
        .h(height)
        .bg(color)
}

/// Fluent 3×16px vertical selection indicator (`relative` parent required).
pub fn selection_mark(color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(div().w(px(3.0)).h(px(16.0)).rounded(px(2.0)).bg(color))
}

/// Standard Fluent 2 confirm/action dialog width.
pub const DIALOG_WIDTH_CONFIRM: f32 = 420.0;
/// Wide Fluent 2 dialog width for update notes and loadout import.
pub const DIALOG_WIDTH_WIDE: f32 = 620.0;
/// Minimum width for primary/cancel buttons in dialog footers.
pub const DIALOG_ACTION_MIN_W: f32 = 96.0;

/// Apply shared Fluent 2 dialog chrome: zero default padding/gap, opaque flyout surface,
/// hairline strong border, two-layer shadow, no corner close button, and fade-slide entrance.
pub fn dialog_surface(dialog: Dialog, width: f32, closable: bool, p: &ShellPalette) -> Dialog {
    dialog
        .width(px(width))
        .centered()
        .p_0()
        .gap_0()
        .bg(p.flyout)
        .border_color(p.stroke_strong)
        .rounded(theme::RADIUS_SURFACE)
        .shadow(flyout_shadow(p.is_dark))
        .text_size(px(13.0))
        .entrance(DialogEntrance::FadeSlide)
        .close_button(false)
        .overlay_closable(closable)
        .keyboard(closable)
}

/// Shared Fluent 2 dialog title in display font (`20px`, `LABEL_WEIGHT`).
pub fn dialog_title(title: impl Into<SharedString>, p: &ShellPalette) -> Div {
    div()
        .font_family(theme::DISPLAY_FONT)
        .text_size(px(20.0))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(p.ink)
        .child(title.into())
}

/// Shared Fluent 2 dialog body container (`pt 22px`, `px 24px`, `pb 20px`).
pub fn dialog_body() -> Div {
    div()
        .pt(px(22.0))
        .px(px(24.0))
        .pb(px(20.0))
        .flex()
        .flex_col()
}

/// Shared Fluent 2 dialog footer strip: top stroke border on `layer` fill, `24×16px` padding.
pub fn dialog_footer(p: &ShellPalette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .px(px(24.0))
        .py(px(16.0))
        .border_t_1()
        .border_color(p.stroke)
        .bg(p.layer)
        .rounded_b(theme::RADIUS_SURFACE)
}

/// Two-layer Fluent 2 dialog shadow.
pub fn flyout_shadow(dark: bool) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.42 } else { 0.14 }),
            offset: point(px(0.0), px(if dark { 12.0 } else { 8.0 })),
            blur_radius: px(if dark { 32.0 } else { 28.0 }),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if dark { 0.25 } else { 0.06 }),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(if dark { 8.0 } else { 6.0 }),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Leftward two-layer Fluent 2 elevation shadow for the overlay inspector drawer.
pub fn overlay_inspector_shadow(dark: bool, progress: f32) -> Vec<BoxShadow> {
    let scale = progress.clamp(0.0, 1.0).powi(2);
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, (if dark { 0.42 } else { 0.14 }) * scale),
            offset: point(px(-6.0), px(0.0)),
            blur_radius: px(if dark { 24.0 } else { 20.0 }),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, (if dark { 0.25 } else { 0.06 }) * scale),
            offset: point(px(-2.0), px(0.0)),
            blur_radius: px(if dark { 8.0 } else { 6.0 }),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Crisp 2px outer Fluent 2 keyboard focus ring (`:focus-visible` only).
pub fn focus_ring(color: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(2.0),
        inset: false,
    }]
}

/// Restore fallback window focus after a dialog closes if the prior trigger is absent or unmounted.
pub fn ensure_focus_after_dialog_close(fallback: &FocusHandle, window: &mut Window, cx: &mut App) {
    if !window.has_active_dialog(cx)
        && window
            .focused(cx)
            .is_none_or(|handle| !handle.is_rendered(window))
    {
        fallback.focus(window, cx);
    }
}

/// Shadow-free Fluent 2 tooltip to avoid halo artifacts over Mica.
pub fn tooltip(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> AnyView {
    let mut tip = Tooltip::new(text.into())
        .shadow_none()
        .rounded(theme::RADIUS_CONTROL)
        .font_family("Segoe UI")
        .font_features(theme::tabular())
        .text_size(px(12.0))
        .line_height(relative(4.0 / 3.0));
    tip.text_style().font_fallbacks = Some(theme::font_fallbacks());
    tip.build(window, cx)
}

/// Indeterminate circular Fluent 2 progress ring.
pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> AnyElement {
    let track = color.opacity(0.22);
    div()
        .size(px(size))
        .flex_shrink_0()
        .with_animation(
            id,
            Animation::new(Duration::from_millis(800)).repeat(),
            move |element, delta| {
                element.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let stroke = (size / 8.0).max(1.5);
                            let center = bounds.center();
                            let radius = f32::from(bounds.size.width) / 2.0 - stroke / 2.0;
                            let ring = |from: f32, sweep: f32| {
                                let mut path = PathBuilder::stroke(px(stroke));
                                let steps = 24;
                                for step in 0..=steps {
                                    let angle = from + sweep * step as f32 / steps as f32;
                                    let at = point(
                                        center.x + px(radius * angle.cos()),
                                        center.y + px(radius * angle.sin()),
                                    );
                                    if step == 0 {
                                        path.move_to(at);
                                    } else {
                                        path.line_to(at);
                                    }
                                }
                                path.build().ok()
                            };
                            let tau = std::f32::consts::TAU;
                            if let Some(path) = ring(0.0, tau) {
                                window.paint_path(path, track);
                            }
                            if let Some(path) = ring(delta * tau - tau / 4.0, tau / 4.0) {
                                window.paint_path(path, color);
                            }
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

/// Standard 32px Fluent 2 button.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    button_face(
        id.into(),
        label.into(),
        icon,
        None,
        None,
        tone,
        false,
        false,
        loading,
        disabled,
        true,
        p,
    )
}

/// Standard 32px Fluent 2 button with hover/swap icon micro-motion.
#[allow(clippy::too_many_arguments)]
pub fn button_motion(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    motion_key: impl Into<SharedString>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    button_face(
        id.into(),
        label.into(),
        icon,
        None,
        Some(motion_key.into()),
        tone,
        false,
        false,
        loading,
        disabled,
        true,
        p,
    )
}

/// Compact 24px Fluent 2 button.
pub fn button_small(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    button_face(
        id.into(),
        label.into(),
        icon,
        None,
        None,
        tone,
        true,
        false,
        loading,
        disabled,
        true,
        p,
    )
}

/// Compact 24px Fluent 2 button with hover/swap icon micro-motion.
#[allow(clippy::too_many_arguments)]
pub fn button_small_motion(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    motion_key: impl Into<SharedString>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    button_face(
        id.into(),
        label.into(),
        icon,
        None,
        Some(motion_key.into()),
        tone,
        true,
        false,
        loading,
        disabled,
        true,
        p,
    )
}

/// Standard 32px Fluent 2 button configured as a `menu_button` trigger (propagates left mouse-down
/// to the parent `Popover` and renders persistent pressed feedback while open).
#[allow(clippy::too_many_arguments)]
pub fn menu_trigger(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    let press = p.press;
    button_face(
        id.into(),
        label.into(),
        icon,
        trailing_icon,
        None,
        tone,
        false,
        false,
        loading,
        disabled,
        false,
        p,
    )
    .styles(move |s| s.selected(move |st| st.bg(press)))
}

/// Standard 32px Fluent 2 menu trigger with hover/swap icon micro-motion on the leading icon.
#[allow(clippy::too_many_arguments)]
pub fn menu_trigger_motion(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    motion_key: impl Into<SharedString>,
    tone: Tone,
    loading: bool,
    disabled: bool,
    p: &ShellPalette,
) -> BaseButton {
    let press = p.press;
    button_face(
        id.into(),
        label.into(),
        icon,
        trailing_icon,
        Some(motion_key.into()),
        tone,
        false,
        false,
        loading,
        disabled,
        false,
        p,
    )
    .styles(move |s| s.selected(move |st| st.bg(press)))
}

/// Fluent 2 `Filter` menu trigger matching `search_field`'s active accent wash when `active` is true.
pub fn filter_menu_trigger_motion(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    motion_key: impl Into<SharedString>,
    active: bool,
    p: &ShellPalette,
) -> BaseButton {
    let press = p.press;
    button_face(
        id.into(),
        label.into(),
        icon,
        trailing_icon,
        Some(motion_key.into()),
        Tone::Plain,
        false,
        active,
        false,
        false,
        false,
        p,
    )
    .font_features(theme::tabular())
    .styles(move |s| s.selected(move |st| st.bg(press)))
}

type MenuBuilder = Rc<dyn Fn(&mut Window, &mut App) -> Vec<FlyoutItem>>;

struct MenuButtonState {
    menu: Option<Entity<FlyoutMenu>>,
    trigger_focus: FocusHandle,
}

#[derive(IntoElement)]
struct MenuButtonPopover {
    id: ElementId,
    anchor: Anchor,
    trigger: BaseButton,
    trigger_focus: Option<FocusHandle>,
    builder: MenuBuilder,
}

impl RenderOnce for MenuButtonPopover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let builder = self.builder;
        let menu_state = window.use_keyed_state(self.id.clone(), cx, |_, cx| MenuButtonState {
            menu: None,
            trigger_focus: cx.focus_handle(),
        });
        let trigger_focus = self
            .trigger_focus
            .unwrap_or_else(|| menu_state.read(cx).trigger_focus.clone());
        let trigger = self.trigger.track_focus(&trigger_focus);

        Popover::new(SharedString::from(format!("popover:{:?}", self.id)))
            .appearance(false)
            .overlay_closable(false)
            .trigger(trigger)
            .anchor(self.anchor)
            .on_open_change({
                let menu_state = menu_state.clone();
                move |open, _, cx| {
                    if !open {
                        menu_state.update(cx, |state, _| {
                            state.menu = None;
                        });
                    }
                }
            })
            .content(
                move |_, window, cx| match menu_state.read(cx).menu.clone() {
                    Some(menu) => menu,
                    None => {
                        let menu =
                            cx.new(|cx| FlyoutMenu::new_dynamic(builder.clone(), window, cx));
                        menu_state.update(cx, |state, _| {
                            state.menu = Some(menu.clone());
                        });
                        menu.focus_handle(cx).focus(window, cx);

                        let popover_state = cx.entity().downgrade();
                        let weak_menu_state = menu_state.downgrade();
                        let trigger_focus = trigger_focus.clone();
                        window
                            .subscribe(
                                &menu,
                                cx,
                                move |menu_entity, _: &DismissEvent, window, cx| {
                                    let restore_trigger = menu_entity.read(cx).dismissed_by_key();
                                    if let Some(popover_state) = popover_state.upgrade() {
                                        popover_state.update(cx, |state, cx| {
                                            state.dismiss(window, cx);
                                        });
                                    }
                                    if restore_trigger && trigger_focus.is_rendered(window) {
                                        trigger_focus.focus(window, cx);
                                    }
                                    let _ = weak_menu_state.update(cx, |state, _| {
                                        state.menu = None;
                                    });
                                },
                            )
                            .detach();

                        menu
                    }
                },
            )
    }
}

/// Fluent 2 menu trigger wrapped in an anchored `FlyoutMenu` popover.
/// Bypasses `Popover` when `disabled` is true so disabled triggers cannot open on mouse-down.
pub fn menu_button(
    id: impl Into<ElementId>,
    trigger: BaseButton,
    disabled: bool,
    anchor: Anchor,
    build_items: impl Fn(&mut Window, &mut App) -> Vec<FlyoutItem> + 'static,
) -> AnyElement {
    menu_button_inner(id.into(), trigger, None, disabled, anchor, build_items)
}

/// Fluent 2 menu trigger wrapped in an anchored `FlyoutMenu` popover, bound to a caller-owned
/// trigger `FocusHandle` so sibling controls can restore focus directly to the trigger.
pub fn menu_button_with_focus(
    id: impl Into<ElementId>,
    trigger: BaseButton,
    trigger_focus: FocusHandle,
    disabled: bool,
    anchor: Anchor,
    build_items: impl Fn(&mut Window, &mut App) -> Vec<FlyoutItem> + 'static,
) -> AnyElement {
    menu_button_inner(
        id.into(),
        trigger,
        Some(trigger_focus),
        disabled,
        anchor,
        build_items,
    )
}

fn menu_button_inner(
    id: ElementId,
    trigger: BaseButton,
    trigger_focus: Option<FocusHandle>,
    disabled: bool,
    anchor: Anchor,
    build_items: impl Fn(&mut Window, &mut App) -> Vec<FlyoutItem> + 'static,
) -> AnyElement {
    if disabled {
        return match trigger_focus {
            Some(handle) => trigger.track_focus(&handle).into_any_element(),
            None => trigger.into_any_element(),
        };
    }
    MenuButtonPopover {
        id,
        anchor,
        trigger,
        trigger_focus,
        builder: Rc::new(build_items),
    }
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn button_face(
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    motion_key: Option<SharedString>,
    tone: Tone,
    small: bool,
    active_accent: bool,
    loading: bool,
    disabled: bool,
    stop_mouse_down: bool,
    p: &ShellPalette,
) -> BaseButton {
    let p = *p;
    let clear = Hsla::transparent_black();
    let (bg, fg, border) = match tone {
        Tone::Plain if active_accent => (
            theme::mix(p.control_face, p.accent, 0.09),
            p.ink,
            p.accent.opacity(0.55),
        ),
        Tone::Plain => (p.control_face, p.ink, p.stroke),
        Tone::Accent => (p.accent, p.on_accent, clear),
        Tone::Danger => (p.danger, p.on_danger, clear),
        Tone::Ghost => (clear, p.ink, clear),
    };
    let leading_fg = if tone == Tone::Plain && active_accent {
        p.accent
    } else {
        fg
    };
    let icon_only = label.is_empty() && trailing_icon.is_none() && (icon.is_some() || loading);
    let height = if small { px(24.0) } else { px(32.0) };
    let glyph_px = if small { 12.0 } else { 14.0 };
    let inert = disabled || loading;

    BaseButton::new(id.clone())
        .relative()
        .h(height)
        .when(icon_only, |b| b.w(height))
        .when(!icon_only, |b| b.px(if small { px(8.0) } else { px(12.0) }))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(theme::RADIUS_CONTROL)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(13.0))
        .font_weight(FontWeight::NORMAL)
        .whitespace_nowrap()
        .when(!inert, |b| {
            b.cursor_pointer()
                .hover(move |s| match tone {
                    Tone::Plain if active_accent => {
                        s.bg(theme::mix(p.control_hover, p.accent, 0.14))
                    }
                    Tone::Plain => s.bg(p.control_hover),
                    Tone::Ghost => s.bg(p.hover),
                    Tone::Accent => s.bg(brighter(p.accent)),
                    Tone::Danger => s.bg(brighter(p.danger)),
                })
                .active(move |s| match tone {
                    Tone::Plain | Tone::Ghost => s.bg(p.press).text_color(p.muted),
                    Tone::Accent => s.bg(p.accent.opacity(0.9)),
                    Tone::Danger => s.bg(p.danger.opacity(0.9)),
                })
        })
        .focus_visible(move |s| s.shadow(focus_ring(p.accent)))
        .when(tone == Tone::Plain && !active_accent, |b| {
            b.child(control_edge(&p))
        })
        .when(tone == Tone::Plain && active_accent, |b| {
            b.child(accent_edge(p.accent, px(1.0)))
        })
        .disabled(inert)
        .when(disabled && !loading, |b| b.opacity(0.5))
        .when(!label.is_empty(), |b| b.accessibility_label(label.clone()))
        .when(loading, |b| {
            b.child(spinner((id.clone(), "spin"), glyph_px, leading_fg))
        })
        .when(!loading, |b| {
            b.when_some(icon, |b, name| match motion_key.clone() {
                Some(key) => b.child(
                    div()
                        .flex_shrink_0()
                        .text_color(leading_fg)
                        .child(motion::icon::MovingIcon::new(key, name, px(glyph_px))),
                ),
                None => b.child(Icon::new(name).size(px(glyph_px)).text_color(leading_fg)),
            })
        })
        .when(!label.is_empty(), |b| b.child(label))
        .when_some(trailing_icon, |b, name| {
            let trailing_fg = if tone == Tone::Plain { p.muted } else { fg };
            b.child(Icon::new(name).size(px(12.0)).text_color(trailing_fg))
        })
        .when(!inert && icon.is_some(), |b| {
            b.when_some(motion_key, |b, key| b.child(motion::icon::icon_probe(key)))
        })
        .when(stop_mouse_down, |b| {
            b.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        })
}

/// 40×20px Fluent 2 toggle switch with growing/stretching thumb.
pub fn switch(
    id: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> BaseButton {
    let id: SharedString = id.into();
    let p = theme::shell_palette(cx);
    let offset = transition(
        (ElementId::Name(id.clone()), "thumb"),
        if checked { 20.0_f32 } else { 0.0_f32 },
        motion::fluent(motion::MOTION_MED_MS, motion::ease_move),
        window,
        cx,
    );
    let group: SharedString = format!("sw-grp-{id}").into();
    let thumb = if checked { p.on_accent } else { p.muted };

    BaseButton::new(ElementId::Name(id))
        .group(group.clone())
        .role(RoleOverride::from(gpui_kit::Role::Switch))
        .accessibility_label(aria_label.into())
        .relative()
        .w(px(40.0))
        .h(px(20.0))
        .flex_shrink_0()
        .rounded(px(10.0))
        .border_1()
        .border_color(if checked { p.accent } else { p.muted })
        .bg(if checked {
            p.accent
        } else {
            Hsla::transparent_black()
        })
        .when(!disabled, |b| b.cursor_pointer())
        .when(checked && !disabled, |b| {
            b.hover(move |s| s.bg(brighter(p.accent)))
        })
        .focus_visible(move |s| s.shadow(focus_ring(p.accent)))
        .disabled(disabled)
        .when(disabled, |b| b.opacity(0.5))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(offset))
                .w(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("switch-thumb")
                        .size(px(12.0))
                        .rounded_full()
                        .bg(thumb)
                        .group_hover(group.clone(), |s| s.size(px(14.0)))
                        .group_active(group, |s| s.w(px(17.0)).h(px(14.0))),
                ),
        )
        .on_click(move |_, window, cx| on_change(!checked, window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Fluent 2 settings toggle: muted `"On"` / `"Off"` label beside `switch`.
pub fn toggle(
    id: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let p = theme::shell_palette(cx);
    let sw = switch(id, aria_label, checked, disabled, on_change, window, cx);
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .min_w(px(26.0))
                .flex()
                .justify_end()
                .text_size(px(13.0))
                .text_color(p.muted)
                .child(if checked { "On" } else { "Off" }),
        )
        .child(sw)
        .into_any_element()
}

/// 32px Fluent 2 text box wrapper with bottom bevel and 2px focus accent bar.
pub fn text_field(
    state: &Entity<InputState>,
    input: Input,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let p = theme::shell_palette(cx);
    let focused = enabled && state.read(cx).focus_handle(cx).is_focused(window);
    let face = div()
        .relative()
        .size_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .border_1()
        .border_color(p.stroke)
        .rounded(theme::RADIUS_CONTROL)
        .bg(p.control_face)
        .when(!focused, |d| d.child(control_edge(&p)))
        .child(
            input
                .appearance(false)
                .px_0()
                .py_0()
                .w_full()
                .text_size(px(13.0)),
        );
    div()
        .relative()
        .h(px(32.0))
        .child(face)
        .when(focused, |d| d.child(accent_edge(p.accent, px(2.0))))
}

/// 32px Fluent 2 search box with active-filter accent tint and `/` keycap hint.
pub fn search_field(state: &Entity<InputState>, window: &Window, cx: &App) -> Div {
    let p = theme::shell_palette(cx);
    let st = state.read(cx);
    let value = st.value();
    let empty = value.is_empty();
    let filled = !value.trim().is_empty();
    let focused = st.focus_handle(cx).is_focused(window);
    let (border, bg) = if filled {
        (
            p.accent.opacity(0.55),
            theme::mix(p.control_face, p.accent, 0.09),
        )
    } else if focused {
        (p.stroke, p.layer_strong)
    } else {
        (p.stroke, p.control_face)
    };
    let edge = if focused {
        Some(px(2.0))
    } else {
        filled.then_some(px(1.0))
    };
    let hover = p.control_hover;

    let face = div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        .rounded(theme::RADIUS_CONTROL)
        .border_1()
        .border_color(border)
        .bg(bg)
        .when(!filled && !focused, |d| d.hover(move |s| s.bg(hover)))
        .when(edge.is_none(), |d| d.child(control_edge(&p)))
        .child(
            Input::new(state)
                .appearance(false)
                .cleanable(true)
                .h_full()
                .w_full()
                .pl(px(9.0))
                .pr(px(6.0))
                .gap(px(8.0))
                .text_size(px(13.0))
                .prefix(
                    Icon::new(IconName::Search)
                        .size(px(14.0))
                        .text_color(if filled { p.accent } else { p.muted }),
                )
                .when(empty && !focused, |input| {
                    input.suffix(
                        div()
                            .px(px(5.0))
                            .border_1()
                            .border_color(p.stroke_strong)
                            .rounded(px(3.0))
                            .text_size(px(11.0))
                            .text_color(p.faint)
                            .child("/"),
                    )
                }),
        );

    div()
        .relative()
        .h(px(32.0))
        .child(face)
        .when_some(edge, |d, h| d.child(accent_edge(p.accent, h)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Raised Fluent 2 capsule state pill (`26px`, dot or spinner).
pub fn state_pill(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tone: StateTone,
    p: &ShellPalette,
) -> AnyElement {
    let dot_color = match tone {
        StateTone::Ok => p.success,
        StateTone::Warn => p.warning,
        StateTone::Danger => p.danger,
        StateTone::Busy => p.accent,
        StateTone::Neutral => p.faint,
    };
    div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .h(px(26.0))
        .px(px(11.0))
        .flex_shrink_0()
        .border_1()
        .border_color(p.stroke)
        .rounded(theme::RADIUS_PILL)
        .bg(p.layer_strong)
        .text_size(px(12.0))
        .text_color(p.ink)
        .whitespace_nowrap()
        .child(if tone == StateTone::Busy {
            spinner(id, 10.0, p.accent)
        } else {
            div()
                .size(px(8.0))
                .rounded_full()
                .bg(dot_color)
                .into_any_element()
        })
        .child(text.into())
        .into_any_element()
}

/// Keyboard shortcut keycap badge with 2px bottom edge.
pub fn keycap(text: &'static str, p: &ShellPalette) -> Div {
    div()
        .px(px(8.0))
        .py(px(2.0))
        .border_1()
        .border_b_2()
        .border_color(p.stroke_strong)
        .rounded(theme::RADIUS_CONTROL)
        .bg(p.control_face)
        .text_size(px(12.0))
        .text_color(p.ink)
        .whitespace_nowrap()
        .child(text)
}
