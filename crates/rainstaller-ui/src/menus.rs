use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    Anchor, AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding, MouseButton,
    ParentElement as _, Pixels, Point, Render, Role, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored,
    assets::IconName,
    base::{A11yDisabledExt as _, DeferredPopover, POPUP_PRIORITY, layer_priority},
    component::Icon,
    deferred, div, point,
    prelude::FluentBuilder as _,
    px, size,
};

use crate::{motion, theme, window::RainstallerWindow};

gpui_kit::actions!(
    flyout_menu,
    [
        FlyoutMenuUp,
        FlyoutMenuDown,
        FlyoutMenuHome,
        FlyoutMenuEnd,
        FlyoutMenuConfirm,
        FlyoutMenuDismiss,
    ]
);

pub const MENU_KEY_CONTEXT: &str = "FlyoutMenu";
pub const MENU_ENTER_MS: u64 = motion::MENU_MS;
pub const MENU_VIEWPORT_MARGIN: f32 = 8.0;

/// Register keyboard navigation bindings for active `FlyoutMenu` overlays.
pub fn bind_menu_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", FlyoutMenuUp, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("down", FlyoutMenuDown, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("home", FlyoutMenuHome, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("end", FlyoutMenuEnd, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("enter", FlyoutMenuConfirm, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("space", FlyoutMenuConfirm, Some(MENU_KEY_CONTEXT)),
        KeyBinding::new("escape", FlyoutMenuDismiss, Some(MENU_KEY_CONTEXT)),
    ]);
}

pub type MenuClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type MenuItemsBuilder = Rc<dyn Fn(&mut Window, &mut App) -> Vec<FlyoutItem>>;

pub struct MenuEntry {
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub checked: bool,
    pub meta: Option<SharedString>,
    pub keep_open: bool,
    pub disabled: bool,
    pub danger: bool,
    pub on_click: Option<MenuClickHandler>,
}

impl MenuEntry {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            checked: false,
            meta: None,
            keep_open: false,
            disabled: false,
            danger: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    pub fn keep_open(mut self, keep_open: bool) -> Self {
        self.keep_open = keep_open;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

pub enum FlyoutItem {
    Action(MenuEntry),
    Section(SharedString),
    Separator,
}

/// Drop empty sections and leading, trailing, or consecutive separators.
pub fn normalize_items(items: Vec<FlyoutItem>) -> Vec<FlyoutItem> {
    let mut out = Vec::with_capacity(items.len());
    let mut pending_section: Option<SharedString> = None;
    let mut pending_separator = false;
    for item in items {
        match item {
            FlyoutItem::Separator => {
                pending_section = None;
                if !out.is_empty() {
                    pending_separator = true;
                }
            }
            FlyoutItem::Section(title) => {
                pending_section = Some(title);
            }
            FlyoutItem::Action(entry) => {
                if pending_separator {
                    out.push(FlyoutItem::Separator);
                    pending_separator = false;
                }
                if let Some(title) = pending_section.take() {
                    out.push(FlyoutItem::Section(title));
                }
                out.push(FlyoutItem::Action(entry));
            }
        }
    }
    out
}

/// Fluent 2 entrance fade (`0.0 -> 1.0`) over `MENU_ENTER_MS`; returns `(opacity, animating)`.
pub fn menu_enter_progress(elapsed: Duration, reduce_motion: bool) -> (f32, bool) {
    if reduce_motion {
        return (1.0, false);
    }
    let duration_secs = MENU_ENTER_MS as f32 / 1000.0;
    let raw = (elapsed.as_secs_f32() / duration_secs).clamp(0.0, 1.0);
    (motion::ease_out(raw), raw < 1.0)
}

/// Vertical entrance nudge offset (`NUDGE_PX -> 0px`) paired with `menu_enter_progress`.
pub fn menu_enter_offset_y(elapsed: Duration, reduce_motion: bool) -> f32 {
    let (progress, _) = menu_enter_progress(elapsed, reduce_motion);
    motion::NUDGE_PX * (1.0 - progress)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuNavStep {
    Next,
    Prev,
    First,
    Last,
}

fn is_enabled_action(item: &FlyoutItem) -> bool {
    matches!(item, FlyoutItem::Action(entry) if !entry.disabled)
}

/// Step keyboard selection across enabled `Action` rows, wrapping on `Next`/`Prev`.
pub fn step_selection(
    items: &[FlyoutItem],
    current: Option<usize>,
    step: MenuNavStep,
) -> Option<usize> {
    let len = items.len();
    if len == 0 {
        return None;
    }
    match step {
        MenuNavStep::First => items.iter().position(is_enabled_action),
        MenuNavStep::Last => items.iter().rposition(is_enabled_action),
        MenuNavStep::Next => {
            let start = current.map_or(0, |ix| (ix + 1) % len);
            (0..len)
                .map(|offset| (start + offset) % len)
                .find(|&ix| is_enabled_action(&items[ix]))
        }
        MenuNavStep::Prev => {
            let start = current.map_or(len - 1, |ix| (ix + len - 1) % len);
            (0..len)
                .map(|offset| (start + len - offset) % len)
                .find(|&ix| is_enabled_action(&items[ix]))
        }
    }
}

/// Synchronize pointer hover with `selected_index` so pointer and keyboard never paint two highlights.
pub(crate) fn sync_hover_selection(
    selected_index: &mut Option<usize>,
    keyboard_nav: &mut bool,
    ix: usize,
    disabled: bool,
    hovered: bool,
) -> bool {
    if disabled {
        if hovered && selected_index.is_some() {
            *selected_index = None;
            *keyboard_nav = false;
            return true;
        }
        return false;
    }
    if hovered {
        if *selected_index != Some(ix) || *keyboard_nav {
            *selected_index = Some(ix);
            *keyboard_nav = false;
            return true;
        }
    } else if !*keyboard_nav && *selected_index == Some(ix) {
        *selected_index = None;
        return true;
    }
    false
}

/// Replace menu items in place for `keep_open` toggles while keeping keyboard selection valid.
pub(crate) fn apply_keep_open_refresh(
    items: &mut Vec<FlyoutItem>,
    selected_index: &mut Option<usize>,
    keyboard_nav: bool,
    next_items: Vec<FlyoutItem>,
) {
    *items = normalize_items(next_items);
    if let Some(ix) = *selected_index
        && !items.get(ix).is_some_and(is_enabled_action)
    {
        *selected_index = if keyboard_nav {
            let clamped = ix.min(items.len().saturating_sub(1));
            step_selection(items, Some(clamped), MenuNavStep::Prev)
                .or_else(|| step_selection(items, None, MenuNavStep::First))
        } else {
            None
        };
    }
}

/// Estimate rendered menu dimensions for viewport-edge anchor flipping before layout.
pub fn estimate_menu_size(items: &[FlyoutItem]) -> Size<Pixels> {
    let mut height = 8.0_f32;
    let mut max_chars = 0usize;
    for item in items {
        match item {
            FlyoutItem::Action(entry) => {
                height += 30.0;
                let meta_chars = entry.meta.as_ref().map_or(0, |m| m.chars().count() + 3);
                max_chars = max_chars.max(entry.label.chars().count() + meta_chars);
            }
            FlyoutItem::Section(title) => {
                height += 24.0;
                max_chars = max_chars.max(title.chars().count());
            }
            FlyoutItem::Separator => {
                height += 9.0;
            }
        }
    }
    let width = (max_chars as f32 * 7.5 + 56.0)
        .max(220.0)
        .clamp(180.0, 320.0);
    size(px(width), px(height))
}

fn resolve_axis(pos: f32, extent: f32, viewport: f32, margin: f32) -> (f32, bool) {
    let max_start = (viewport - extent - margin).max(margin);
    if pos + extent + margin <= viewport {
        (pos.clamp(margin, max_start), false)
    } else if pos - extent >= margin {
        let max_end = (viewport - margin).max(margin + extent);
        (pos.clamp(margin + extent, max_end), true)
    } else {
        (pos.clamp(margin, max_start), false)
    }
}

/// Resolve context-menu anchor and origin, flipping at right/bottom edges and clamping inside `margin`.
pub fn resolve_context_menu_anchor(
    click_pos: Point<Pixels>,
    menu_size: Size<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> (Point<Pixels>, Anchor) {
    let m = f32::from(margin);
    let (x, flip_x) = resolve_axis(
        f32::from(click_pos.x),
        f32::from(menu_size.width),
        f32::from(viewport.width),
        m,
    );
    let (y, flip_y) = resolve_axis(
        f32::from(click_pos.y),
        f32::from(menu_size.height),
        f32::from(viewport.height),
        m,
    );
    let anchor = match (flip_x, flip_y) {
        (false, false) => Anchor::TopLeft,
        (true, false) => Anchor::TopRight,
        (false, true) => Anchor::BottomLeft,
        (true, true) => Anchor::BottomRight,
    };
    (point(px(x), px(y)), anchor)
}

pub struct FlyoutMenu {
    items: Vec<FlyoutItem>,
    rebuild: Option<MenuItemsBuilder>,
    opened: Instant,
    focus_handle: FocusHandle,
    selected_index: Option<usize>,
    keyboard_nav: bool,
    dismissed_by_key: bool,
}

impl FlyoutMenu {
    pub fn new(items: Vec<FlyoutItem>, cx: &mut Context<Self>) -> Self {
        Self {
            items: normalize_items(items),
            rebuild: None,
            opened: Instant::now(),
            focus_handle: cx.focus_handle(),
            selected_index: None,
            keyboard_nav: false,
            dismissed_by_key: false,
        }
    }

    pub fn new_dynamic(
        builder: MenuItemsBuilder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let items = normalize_items((builder)(window, cx));
        Self {
            items,
            rebuild: Some(builder),
            opened: Instant::now(),
            focus_handle: cx.focus_handle(),
            selected_index: None,
            keyboard_nav: false,
            dismissed_by_key: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[FlyoutItem] {
        &self.items
    }

    pub(crate) fn dismissed_by_key(&self) -> bool {
        self.dismissed_by_key
    }

    fn move_selection(&mut self, step: MenuNavStep, cx: &mut Context<Self>) {
        if let Some(next) = step_selection(&self.items, self.selected_index, step) {
            self.selected_index = Some(next);
            self.keyboard_nav = true;
            cx.notify();
        }
    }

    fn activate_index(
        &mut self,
        ix: usize,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (on_click, keep_open) = match self.items.get(ix) {
            Some(FlyoutItem::Action(entry)) if !entry.disabled => {
                (entry.on_click.clone(), entry.keep_open)
            }
            _ => return,
        };
        if keep_open {
            if let Some(handler) = on_click {
                handler(window, cx);
            }
            if let Some(rebuild) = self.rebuild.clone() {
                let next = (rebuild)(window, cx);
                apply_keep_open_refresh(
                    &mut self.items,
                    &mut self.selected_index,
                    self.keyboard_nav,
                    next,
                );
            }
            cx.notify();
            return;
        }
        self.dismissed_by_key = from_keyboard;
        // Dismiss before running on_click so restored focus never overwrites a dialog opened by the action.
        cx.emit(DismissEvent);
        if let Some(handler) = on_click {
            handler(window, cx);
        }
    }
}

impl EventEmitter<DismissEvent> for FlyoutMenu {}

impl Focusable for FlyoutMenu {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for FlyoutMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_empty() {
            return div().into_any_element();
        }
        let p = theme::shell_palette(cx);
        let elapsed = self.opened.elapsed();
        let reduce_motion = cx.reduce_motion();
        let (progress, animating) = menu_enter_progress(elapsed, reduce_motion);
        let offset_y = menu_enter_offset_y(elapsed, reduce_motion);
        if animating {
            window.request_animation_frame();
        }

        let has_leading_col = self.items.iter().any(|item| {
            matches!(item, FlyoutItem::Action(entry) if entry.icon.is_some() || entry.checked)
        });
        let action_count = self
            .items
            .iter()
            .filter(|item| matches!(item, FlyoutItem::Action(_)))
            .count();

        let mut action_pos = 0usize;
        let rows: Vec<AnyElement> = self
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| match item {
                FlyoutItem::Separator => div()
                    .h(px(1.0))
                    .my(px(4.0))
                    .mx(px(6.0))
                    .bg(p.stroke)
                    .into_any_element(),
                FlyoutItem::Section(title) => div()
                    .h(px(24.0))
                    .px(px(10.0))
                    .pt(px(4.0))
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.muted)
                    .child(title.clone())
                    .into_any_element(),
                FlyoutItem::Action(entry) => {
                    action_pos += 1;
                    let disabled = entry.disabled;
                    let selected = !disabled && self.selected_index == Some(ix);
                    let bg = if selected {
                        if entry.danger {
                            p.badge_danger_bg
                        } else {
                            p.hover
                        }
                    } else {
                        Hsla::transparent_black()
                    };
                    let text_color = if disabled {
                        p.faint
                    } else if entry.danger {
                        p.danger
                    } else {
                        p.ink
                    };
                    let leading_icon = if entry.checked {
                        Some(IconName::Check)
                    } else {
                        entry.icon
                    };
                    let icon_color = if disabled {
                        p.faint
                    } else if entry.checked {
                        p.accent
                    } else if entry.danger {
                        p.danger
                    } else {
                        p.muted
                    };

                    div()
                        .id(("flyout-item", ix))
                        .h(px(30.0))
                        .px(px(10.0))
                        .gap(px(10.0))
                        .rounded(theme::RADIUS_CONTROL)
                        .flex()
                        .items_center()
                        .bg(bg)
                        .text_color(text_color)
                        .when(!disabled, |d| d.cursor_pointer())
                        .role(Role::MenuItem)
                        .aria_label(entry.label.clone())
                        .aria_position_in_set(action_pos)
                        .aria_size_of_set(action_count)
                        .when(selected, |d| d.aria_active_descendant())
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if sync_hover_selection(
                                &mut this.selected_index,
                                &mut this.keyboard_nav,
                                ix,
                                disabled,
                                *hovered,
                            ) {
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .when(!disabled, |d| {
                            d.on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_index(ix, false, window, cx);
                            }))
                        })
                        .when(has_leading_col, |d| {
                            d.child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .when_some(leading_icon, |slot, icon| {
                                        slot.child(
                                            Icon::new(icon).size(px(14.0)).text_color(icon_color),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(entry.label.clone()),
                        )
                        .when_some(entry.meta.clone(), |d, meta| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .font_features(theme::tabular())
                                    .text_size(px(11.0))
                                    .text_color(if disabled { p.faint } else { p.muted })
                                    .child(meta),
                            )
                        })
                        .a11y_disabled(disabled)
                        .into_any_element()
                }
            })
            .collect();

        div()
            .id("flyout-menu")
            .role(Role::Menu)
            .track_focus(&self.focus_handle)
            .key_context(MENU_KEY_CONTEXT)
            .occlude()
            .min_w(px(180.0))
            .max_w(px(320.0))
            .p(px(4.0))
            .bg(p.flyout)
            .border_1()
            .border_color(p.stroke_strong)
            .rounded(theme::RADIUS_SURFACE)
            .when(animating, |d| d.relative().top(px(offset_y)))
            .opacity(progress)
            .font_family(theme::SANS_FONT)
            .font_weight(FontWeight::NORMAL)
            .text_size(px(13.0))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.dismissed_by_key = false;
                cx.emit(DismissEvent);
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuUp, _, cx| {
                this.move_selection(MenuNavStep::Prev, cx);
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuDown, _, cx| {
                this.move_selection(MenuNavStep::Next, cx);
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuHome, _, cx| {
                this.move_selection(MenuNavStep::First, cx);
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuEnd, _, cx| {
                this.move_selection(MenuNavStep::Last, cx);
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuConfirm, window, cx| {
                if let Some(ix) = this.selected_index {
                    this.activate_index(ix, true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FlyoutMenuDismiss, _, cx| {
                this.dismissed_by_key = true;
                cx.emit(DismissEvent);
            }))
            .children(rows)
            .into_any_element()
    }
}

pub struct ActiveContextMenu {
    pub menu: Entity<FlyoutMenu>,
    pub click_position: Point<Pixels>,
    pub previous_focus: Option<FocusHandle>,
    pub _dismiss_sub: Subscription,
    pub _deferred_popover: DeferredPopover,
}

/// Render the active context menu with a full-viewport occluding dismiss backdrop.
pub fn render_context_menu_layer(
    active: &ActiveContextMenu,
    window: &mut Window,
    cx: &mut Context<RainstallerWindow>,
) -> AnyElement {
    let viewport = window.viewport_size();
    let menu_size = estimate_menu_size(active.menu.read(cx).items());
    let (pos, anchor) = resolve_context_menu_anchor(
        active.click_position,
        menu_size,
        viewport,
        px(MENU_VIEWPORT_MARGIN),
    );
    let menu = active.menu.clone();
    let dismiss = {
        let menu = menu.clone();
        move |cx: &mut App| {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
        }
    };

    let backdrop = div()
        .id("context-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, {
            let dismiss = dismiss.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                dismiss(cx);
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let dismiss = dismiss.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                dismiss(cx);
            }
        })
        .on_mouse_down(MouseButton::Middle, move |_, _, cx| {
            cx.stop_propagation();
            dismiss(cx);
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        });

    let popup = anchored()
        .position(pos)
        .anchor(anchor)
        .snap_to_window_with_margin(px(MENU_VIEWPORT_MARGIN))
        .child(menu);

    let wrapper = div()
        .relative()
        .w(viewport.width)
        .h(viewport.height)
        .child(backdrop)
        .child(popup);

    deferred(anchored().position(point(px(0.0), px(0.0))).child(wrapper))
        .with_priority(layer_priority(POPUP_PRIORITY))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_enter_progress_eases_and_honors_reduce_motion() {
        let (p0, anim0) = menu_enter_progress(Duration::ZERO, false);
        assert!(p0.abs() < 1e-3 && anim0);

        let (mid, anim_mid) = menu_enter_progress(Duration::from_millis(83), false);
        assert!(mid > 0.5 && mid < 1.0 && anim_mid);

        let (done, anim_done) = menu_enter_progress(Duration::from_millis(MENU_ENTER_MS), false);
        assert!((done - 1.0).abs() < 1e-4 && !anim_done);

        let (reduced, anim_reduced) = menu_enter_progress(Duration::ZERO, true);
        assert!((reduced - 1.0).abs() < 1e-4 && !anim_reduced);
    }

    #[test]
    fn flyout_menu_uses_menu_ms_and_nudge_offset() {
        assert_eq!(MENU_ENTER_MS, motion::MENU_MS);
        assert_eq!(MENU_ENTER_MS, 150);

        let start = menu_enter_offset_y(Duration::ZERO, false);
        assert!(
            (start - motion::NUDGE_PX).abs() < 1e-4,
            "expected 4px start offset, got {start}"
        );

        let mid = menu_enter_offset_y(Duration::from_millis(MENU_ENTER_MS / 2), false);
        assert!(mid > 0.0 && mid < motion::NUDGE_PX, "mid offset {mid}");

        let end = menu_enter_offset_y(Duration::from_millis(MENU_ENTER_MS), false);
        assert!(end.abs() < 1e-4, "expected 0px settled offset, got {end}");

        let reduced = menu_enter_offset_y(Duration::ZERO, true);
        assert!(
            reduced.abs() < 1e-4,
            "expected 0px reduced-motion offset, got {reduced}"
        );
    }

    #[test]
    fn normalize_items_drops_leading_trailing_and_duplicate_separators() {
        let items = vec![
            FlyoutItem::Separator,
            FlyoutItem::Action(MenuEntry::new("A")),
            FlyoutItem::Separator,
            FlyoutItem::Separator,
            FlyoutItem::Action(MenuEntry::new("B")),
            FlyoutItem::Separator,
        ];
        let normalized = normalize_items(items);
        assert_eq!(normalized.len(), 3);
        assert!(matches!(&normalized[0], FlyoutItem::Action(e) if e.label == "A"));
        assert!(matches!(&normalized[1], FlyoutItem::Separator));
        assert!(matches!(&normalized[2], FlyoutItem::Action(e) if e.label == "B"));
        assert!(normalize_items(vec![FlyoutItem::Separator]).is_empty());
    }

    #[test]
    fn step_selection_wraps_skips_disabled_and_handles_all_disabled() {
        let items = vec![
            FlyoutItem::Action(MenuEntry::new("Disabled 0").disabled(true)),
            FlyoutItem::Action(MenuEntry::new("Enabled 1")),
            FlyoutItem::Separator,
            FlyoutItem::Action(MenuEntry::new("Disabled 3").disabled(true)),
            FlyoutItem::Action(MenuEntry::new("Enabled 4")),
        ];
        assert_eq!(step_selection(&items, None, MenuNavStep::Next), Some(1));
        assert_eq!(step_selection(&items, None, MenuNavStep::Prev), Some(4));
        assert_eq!(step_selection(&items, Some(1), MenuNavStep::Next), Some(4));
        assert_eq!(step_selection(&items, Some(4), MenuNavStep::Next), Some(1));
        assert_eq!(step_selection(&items, Some(1), MenuNavStep::Prev), Some(4));
        assert_eq!(step_selection(&items, Some(4), MenuNavStep::First), Some(1));
        assert_eq!(step_selection(&items, Some(1), MenuNavStep::Last), Some(4));

        let all_disabled = vec![
            FlyoutItem::Action(MenuEntry::new("X").disabled(true)),
            FlyoutItem::Separator,
        ];
        assert_eq!(step_selection(&all_disabled, None, MenuNavStep::Next), None);
        assert_eq!(step_selection(&[], None, MenuNavStep::First), None);
    }

    #[test]
    fn sync_hover_selection_keeps_pointer_and_keyboard_highlight_exclusive() {
        let mut selected = Some(1);
        let mut kb = true;

        assert!(!sync_hover_selection(
            &mut selected,
            &mut kb,
            0,
            false,
            false
        ));
        assert_eq!((selected, kb), (Some(1), true));

        assert!(sync_hover_selection(&mut selected, &mut kb, 2, false, true));
        assert_eq!((selected, kb), (Some(2), false));

        assert!(sync_hover_selection(&mut selected, &mut kb, 3, true, true));
        assert_eq!((selected, kb), (None, false));

        assert!(sync_hover_selection(&mut selected, &mut kb, 1, false, true));
        assert!(sync_hover_selection(
            &mut selected,
            &mut kb,
            1,
            false,
            false
        ));
        assert_eq!((selected, kb), (None, false));
    }

    #[test]
    fn resolve_context_menu_anchor_flips_and_clamps_near_viewport_edges() {
        let menu = size(px(200.0), px(120.0));
        let vp = size(px(800.0), px(600.0));
        let m = px(MENU_VIEWPORT_MARGIN);

        let (pos, anchor) = resolve_context_menu_anchor(point(px(100.0), px(100.0)), menu, vp, m);
        assert_eq!(
            (pos, anchor),
            (point(px(100.0), px(100.0)), Anchor::TopLeft)
        );

        let (pos, anchor) = resolve_context_menu_anchor(point(px(760.0), px(100.0)), menu, vp, m);
        assert_eq!(
            (pos, anchor),
            (point(px(760.0), px(100.0)), Anchor::TopRight)
        );

        let (pos, anchor) = resolve_context_menu_anchor(point(px(120.0), px(585.0)), menu, vp, m);
        assert_eq!(
            (pos, anchor),
            (point(px(120.0), px(585.0)), Anchor::BottomLeft)
        );

        let (pos, anchor) = resolve_context_menu_anchor(point(px(770.0), px(590.0)), menu, vp, m);
        assert_eq!(
            (pos, anchor),
            (point(px(770.0), px(590.0)), Anchor::BottomRight)
        );

        let tiny = size(px(240.0), px(150.0));
        let (pos, anchor) = resolve_context_menu_anchor(point(px(110.0), px(70.0)), menu, tiny, m);
        assert_eq!(anchor, Anchor::TopLeft);
        assert_eq!(pos, point(px(32.0), px(22.0)));
    }

    #[test]
    fn normalize_items_handles_sections_and_drops_empty_sections() {
        let items = vec![
            FlyoutItem::Section("EMPTY".into()),
            FlyoutItem::Separator,
            FlyoutItem::Section("TYPE".into()),
            FlyoutItem::Action(MenuEntry::new("All types").checked(true).meta("5")),
            FlyoutItem::Separator,
            FlyoutItem::Section("STATE".into()),
            FlyoutItem::Action(MenuEntry::new("Any state").checked(true).meta("5")),
            FlyoutItem::Separator,
            FlyoutItem::Section("TRAILING_EMPTY".into()),
        ];
        let normalized = normalize_items(items);
        assert_eq!(normalized.len(), 5);
        assert!(matches!(&normalized[0], FlyoutItem::Section(s) if s == "TYPE"));
        assert!(
            matches!(&normalized[1], FlyoutItem::Action(e) if e.label == "All types" && e.checked && e.meta.as_deref() == Some("5"))
        );
        assert!(matches!(&normalized[2], FlyoutItem::Separator));
        assert!(matches!(&normalized[3], FlyoutItem::Section(s) if s == "STATE"));
        assert!(matches!(&normalized[4], FlyoutItem::Action(e) if e.label == "Any state"));
    }

    #[test]
    fn step_selection_skips_section_rows_on_all_nav_steps() {
        let items = vec![
            FlyoutItem::Section("TYPE".into()),
            FlyoutItem::Action(MenuEntry::new("All types")),
            FlyoutItem::Action(MenuEntry::new("Mods only")),
            FlyoutItem::Separator,
            FlyoutItem::Section("STATE".into()),
            FlyoutItem::Action(MenuEntry::new("Any state")),
            FlyoutItem::Action(MenuEntry::new("Needs attention").disabled(true)),
        ];
        assert_eq!(step_selection(&items, None, MenuNavStep::First), Some(1));
        assert_eq!(step_selection(&items, None, MenuNavStep::Last), Some(5));
        assert_eq!(step_selection(&items, None, MenuNavStep::Next), Some(1));
        assert_eq!(step_selection(&items, Some(1), MenuNavStep::Next), Some(2));
        assert_eq!(step_selection(&items, Some(2), MenuNavStep::Next), Some(5));
        assert_eq!(step_selection(&items, Some(5), MenuNavStep::Next), Some(1));
        assert_eq!(step_selection(&items, Some(5), MenuNavStep::Prev), Some(2));
        assert_eq!(step_selection(&items, Some(1), MenuNavStep::Prev), Some(5));
    }

    #[test]
    fn keep_open_refresh_updates_items_in_place_and_clamps_selection() {
        let mut items = normalize_items(vec![
            FlyoutItem::Section("TYPE".into()),
            FlyoutItem::Action(MenuEntry::new("All types").checked(true).keep_open(true)),
            FlyoutItem::Action(MenuEntry::new("Mods only").keep_open(true)),
        ]);
        let mut selected = Some(2);

        // Selecting "Mods only" refreshes items in place; index 2 stays valid and checked flips.
        let refreshed = vec![
            FlyoutItem::Section("TYPE".into()),
            FlyoutItem::Action(MenuEntry::new("All types").keep_open(true)),
            FlyoutItem::Action(MenuEntry::new("Mods only").checked(true).keep_open(true)),
            FlyoutItem::Separator,
            FlyoutItem::Action(MenuEntry::new("Reset filters")),
        ];
        apply_keep_open_refresh(&mut items, &mut selected, true, refreshed);
        assert_eq!(selected, Some(2));
        assert!(matches!(&items[2], FlyoutItem::Action(e) if e.checked));
        assert_eq!(items.len(), 5);

        // If the selected row becomes disabled after refresh, keyboard selection clamps cleanly.
        let disabled_refreshed = vec![
            FlyoutItem::Section("TYPE".into()),
            FlyoutItem::Action(MenuEntry::new("All types").checked(true).keep_open(true)),
            FlyoutItem::Action(MenuEntry::new("Mods only").disabled(true).keep_open(true)),
        ];
        apply_keep_open_refresh(&mut items, &mut selected, true, disabled_refreshed);
        assert_eq!(selected, Some(1));

        // In pointer mode (keyboard_nav = false), invalid selection clears to None.
        let mut ptr_selected = Some(4);
        apply_keep_open_refresh(
            &mut items,
            &mut ptr_selected,
            false,
            vec![
                FlyoutItem::Section("TYPE".into()),
                FlyoutItem::Action(MenuEntry::new("All types").checked(true).keep_open(true)),
            ],
        );
        assert_eq!(ptr_selected, None);
    }
}
