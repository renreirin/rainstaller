//! Custom Fluent 2 bottom-right toast overlay (shadow-free, opaque surface, hover pause).

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, assets::IconName,
    component::Icon, deferred, div, point, prelude::FluentBuilder as _, px, relative,
};

use crate::{
    controls::{self, Tone},
    theme,
    window::RainstallerWindow,
};

pub const MAX_LIVE_TOASTS: usize = 4;
pub const TOAST_MAX_WIDTH: f32 = 380.0;
pub const TOAST_ENTER_MS: u64 = 250;
pub const TOAST_EXIT_MS: u64 = 167;
pub const TOAST_REAP_MS: u64 = 170;
pub const TOAST_HOVER_LINGER_MS: u64 = 2500;
pub const TOAST_DURATION_SUCCESS_MS: u64 = 3000;
pub const TOAST_DURATION_DEFAULT_MS: u64 = 5000;
pub const TOAST_TICK_INTERVAL: Duration = Duration::from_millis(120);

pub type ToastActionHandler =
    Rc<dyn Fn(&mut RainstallerWindow, &mut Window, &mut Context<RainstallerWindow>) + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    pub fn default_duration(self) -> Duration {
        match self {
            Self::Success => Duration::from_millis(TOAST_DURATION_SUCCESS_MS),
            Self::Info | Self::Warning | Self::Error => {
                Duration::from_millis(TOAST_DURATION_DEFAULT_MS)
            }
        }
    }
}

#[derive(Clone)]
pub struct ToastAction {
    pub label: SharedString,
    pub tone: Tone,
    pub on_click: ToastActionHandler,
}

pub struct Toast {
    pub kind: ToastKind,
    pub title: Option<SharedString>,
    pub text: SharedString,
    pub duration: Duration,
    pub dedup_key: Option<&'static str>,
    pub actions: Vec<ToastAction>,
}

impl Toast {
    fn new(kind: ToastKind, text: impl Into<SharedString>) -> Self {
        Self {
            kind,
            title: None,
            text: text.into(),
            duration: kind.default_duration(),
            dedup_key: None,
            actions: Vec::new(),
        }
    }

    pub fn info(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Info, text)
    }

    pub fn success(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Success, text)
    }

    pub fn warning(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Warning, text)
    }

    pub fn error(text: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Error, text)
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn dedup_key(mut self, key: &'static str) -> Self {
        self.dedup_key = Some(key);
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        tone: Tone,
        handler: impl Fn(&mut RainstallerWindow, &mut Window, &mut Context<RainstallerWindow>) + 'static,
    ) -> Self {
        self.actions.push(ToastAction {
            label: label.into(),
            tone,
            on_click: Rc::new(handler),
        });
        self
    }
}

pub struct ToastEntry {
    pub id: u64,
    pub kind: ToastKind,
    pub title: Option<SharedString>,
    pub text: SharedString,
    pub dedup_key: Option<&'static str>,
    pub actions: Vec<ToastAction>,
    pub born: Instant,
    pub expires: Option<Instant>,
    pub hovered: bool,
    pub leaving: Option<Instant>,
}

/// Manages active and exiting toasts with hover-pause, deduplication, and eviction cap.
#[derive(Default)]
pub struct ToastStore {
    seq: u64,
    entries: Vec<ToastEntry>,
}

impl ToastStore {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[ToastEntry] {
        &self.entries
    }

    pub fn push(&mut self, toast: Toast, now: Instant) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        let id = self.seq;

        if let Some(key) = toast.dedup_key {
            self.entries
                .retain(|entry| entry.leaving.is_some() || entry.dedup_key != Some(key));
        }

        let live = self.entries.iter().filter(|t| t.leaving.is_none()).count();
        if live >= MAX_LIVE_TOASTS {
            let mut excess = live - (MAX_LIVE_TOASTS - 1);
            for entry in self.entries.iter_mut().filter(|t| t.leaving.is_none()) {
                if excess == 0 {
                    break;
                }
                entry.leaving = Some(now);
                excess -= 1;
            }
        }

        self.entries.push(ToastEntry {
            id,
            kind: toast.kind,
            title: toast.title,
            text: toast.text,
            dedup_key: toast.dedup_key,
            actions: toast.actions,
            born: now,
            expires: Some(now + toast.duration),
            hovered: false,
            leaving: None,
        });
        id
    }

    pub fn dismiss(&mut self, id: u64, now: Instant, reduce_motion: bool) -> bool {
        if reduce_motion {
            let before = self.entries.len();
            self.entries.retain(|t| t.id != id);
            return self.entries.len() != before;
        }
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|t| t.id == id && t.leaving.is_none())
        {
            entry.leaving = Some(now);
            return true;
        }
        false
    }

    pub fn set_hovered(&mut self, id: u64, hovered: bool, now: Instant) -> bool {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|t| t.id == id && t.leaving.is_none())
        else {
            return false;
        };
        if entry.hovered == hovered {
            return false;
        }
        entry.hovered = hovered;
        entry.expires = if hovered {
            None
        } else {
            Some(now + Duration::from_millis(TOAST_HOVER_LINGER_MS))
        };
        true
    }

    pub fn is_leaving(&self, id: u64) -> bool {
        self.entries
            .iter()
            .any(|t| t.id == id && t.leaving.is_some())
    }

    pub fn tick(&mut self, now: Instant, reduce_motion: bool) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            if entry.leaving.is_none() && entry.expires.is_some_and(|at| at <= now) {
                entry.leaving = Some(now);
                changed = true;
            }
        }
        let before = self.entries.len();
        self.entries.retain(|t| {
            t.leaving.is_none_or(|at| {
                !reduce_motion
                    && now.saturating_duration_since(at) < Duration::from_millis(TOAST_REAP_MS)
            })
        });
        changed || before != self.entries.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToastMotion {
    pub entered: f32,
    pub left: f32,
    pub animating: bool,
}

pub fn toast_motion(
    born: Instant,
    leaving: Option<Instant>,
    now: Instant,
    reduce_motion: bool,
) -> ToastMotion {
    let enter = if reduce_motion {
        1.0
    } else {
        (now.saturating_duration_since(born).as_secs_f32() / (TOAST_ENTER_MS as f32 / 1000.0))
            .min(1.0)
    };
    let leave = leaving.map(|at| {
        if reduce_motion {
            1.0
        } else {
            (now.saturating_duration_since(at).as_secs_f32() / (TOAST_EXIT_MS as f32 / 1000.0))
                .min(1.0)
        }
    });
    let animating = enter < 1.0 || leave.is_some_and(|l| l < 1.0);
    ToastMotion {
        entered: theme::ease_out(enter),
        left: leave.map(theme::ease_in).unwrap_or(0.0),
        animating,
    }
}

/// Render the deferred bottom-right shadow-free toast stack above the status bar.
pub fn render_toast_layer(
    store: &ToastStore,
    window: &mut Window,
    cx: &mut Context<RainstallerWindow>,
) -> Option<AnyElement> {
    if store.is_empty() {
        return None;
    }

    let p = theme::shell_palette(cx);
    let reduce = cx.reduce_motion();
    let now = Instant::now();
    let viewport = window.viewport_size();
    let width = px(TOAST_MAX_WIDTH).min((viewport.width - px(40.0)).max(px(0.0)));
    let mut animating = false;

    let stack = div()
        .absolute()
        .right(px(20.0))
        .bottom(px(40.0))
        .w(width)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(store.entries().iter().map(|toast| {
            let id = toast.id;
            let motion = toast_motion(toast.born, toast.leaving, now, reduce);
            if motion.animating {
                animating = true;
            }
            let (icon_name, icon_color) = match toast.kind {
                ToastKind::Info => (IconName::Info, p.accent),
                ToastKind::Success => (IconName::CircleCheck, p.success),
                ToastKind::Warning => (IconName::TriangleAlert, p.warning),
                ToastKind::Error => (IconName::CircleAlert, p.danger),
            };

            div()
                .id(("toast", id))
                .occlude()
                .relative()
                .top(px((1.0 - motion.entered) * 16.0))
                .left(px(motion.left * 24.0))
                .opacity(motion.entered * (1.0 - motion.left))
                .flex()
                .items_start()
                .gap(px(10.0))
                .pl(px(12.0))
                .pr(px(8.0))
                .py(px(10.0))
                .border_1()
                .border_color(p.stroke_strong)
                .rounded(theme::RADIUS_SURFACE)
                .bg(p.flyout)
                .text_color(p.ink)
                .text_size(px(13.0))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.hover_toast(id, *hovered, cx);
                }))
                .child(
                    div()
                        .mt(px(2.0))
                        .flex_shrink_0()
                        .child(Icon::new(icon_name).size(px(15.0)).text_color(icon_color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .map(|d| match &toast.title {
                            Some(title) => d
                                .child(div().font_weight(theme::LABEL_WEIGHT).child(title.clone()))
                                .child(
                                    div()
                                        .mt(px(3.0))
                                        .line_height(relative(1.5))
                                        .text_color(p.muted)
                                        .child(toast.text.clone()),
                                ),
                            None => d.child(toast.text.clone()),
                        })
                        .when(!toast.actions.is_empty(), |d| {
                            d.child(div().flex().flex_wrap().gap(px(6.0)).mt(px(8.0)).children(
                                toast.actions.iter().enumerate().map(|(index, action)| {
                                    let run = Rc::clone(&action.on_click);
                                    controls::button_small(
                                        SharedString::from(format!("toast-{id}-{index}")),
                                        action.label.clone(),
                                        None,
                                        action.tone,
                                        false,
                                        false,
                                        &p,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            if this.is_toast_leaving(id) {
                                                return;
                                            }
                                            this.dismiss_toast(id, cx);
                                            run(this, window, cx);
                                        },
                                    ))
                                }),
                            ))
                        }),
                )
                .child(
                    controls::button_small(
                        SharedString::from(format!("toast-{id}-close")),
                        "",
                        Some(IconName::Close),
                        Tone::Ghost,
                        false,
                        false,
                        &p,
                    )
                    .accessibility_label("Dismiss notification")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dismiss_toast(id, cx);
                    })),
                )
        }));

    if animating {
        window.request_animation_frame();
    }

    Some(
        deferred(
            anchored()
                .position(point(px(0.0), px(0.0)))
                .child(div().w(viewport.width).h(viewport.height).child(stack)),
        )
        .with_priority(50)
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_durations_match_semantic_kinds() {
        assert_eq!(
            ToastKind::Success.default_duration(),
            Duration::from_millis(3000)
        );
        assert_eq!(
            ToastKind::Info.default_duration(),
            Duration::from_millis(5000)
        );
        assert_eq!(
            ToastKind::Warning.default_duration(),
            Duration::from_millis(5000)
        );
        assert_eq!(
            ToastKind::Error.default_duration(),
            Duration::from_millis(5000)
        );
    }

    #[test]
    fn toast_expires_then_reaps_after_exit_duration() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        let id = store.push(Toast::success("Done"), t0);

        assert!(!store.tick(t0 + Duration::from_millis(2999), false));
        assert_eq!(store.entries().len(), 1);
        assert!(!store.is_leaving(id));

        assert!(store.tick(t0 + Duration::from_millis(3000), false));
        assert_eq!(store.entries().len(), 1);
        assert!(store.is_leaving(id));

        assert!(!store.tick(t0 + Duration::from_millis(3169), false));
        assert_eq!(store.entries().len(), 1);

        assert!(store.tick(t0 + Duration::from_millis(3170), false));
        assert!(store.is_empty());
    }

    #[test]
    fn reduced_motion_reaps_immediately_on_expiry_and_dismiss() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        store.push(Toast::success("Quick"), t0);

        assert!(store.tick(t0 + Duration::from_millis(3000), true));
        assert!(store.is_empty());

        let id = store.push(Toast::info("Manual"), t0);
        assert!(store.dismiss(id, t0 + Duration::from_millis(50), true));
        assert!(store.is_empty());
    }

    #[test]
    fn hover_pauses_expiration_and_lingers_after_leave() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        let id = store.push(Toast::info("Held"), t0);

        assert!(store.set_hovered(id, true, t0 + Duration::from_millis(1000)));
        assert!(!store.set_hovered(id, true, t0 + Duration::from_millis(1500)));
        assert!(!store.tick(t0 + Duration::from_secs(60), false));
        assert!(!store.is_leaving(id));

        let leave_at = t0 + Duration::from_secs(60);
        assert!(store.set_hovered(id, false, leave_at));
        assert!(!store.tick(leave_at + Duration::from_millis(2499), false));
        assert!(!store.is_leaving(id));

        assert!(store.tick(leave_at + Duration::from_millis(2500), false));
        assert!(store.is_leaving(id));

        // Hovering a toast already exiting must not resurrect it.
        assert!(!store.set_hovered(id, true, leave_at + Duration::from_millis(2550)));
        assert!(store.tick(leave_at + Duration::from_millis(2670), false));
        assert!(store.is_empty());
    }

    #[test]
    fn pushing_past_cap_evicts_oldest_live_toasts() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        let ids: Vec<u64> = (1..=5)
            .map(|n| {
                store.push(
                    Toast::info(format!("Toast {n}")),
                    t0 + Duration::from_millis(n),
                )
            })
            .collect();

        assert_eq!(store.entries().len(), 5);
        assert!(store.is_leaving(ids[0]));
        for &id in &ids[1..] {
            assert!(!store.is_leaving(id));
        }

        // Already-leaving entry does not count toward the 4-live limit when pushing #6.
        let id6 = store.push(Toast::info("Toast 6"), t0 + Duration::from_millis(10));
        assert!(store.is_leaving(ids[0]));
        assert!(store.is_leaving(ids[1]));
        for &id in &ids[2..] {
            assert!(!store.is_leaving(id));
        }
        assert!(!store.is_leaving(id6));
    }

    #[test]
    fn dedup_key_replaces_existing_live_toast_without_duplicating() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        let first = store.push(Toast::info("v0.1.6 available").dedup_key("app-update"), t0);
        let second = store.push(
            Toast::info("v0.1.6 ready").dedup_key("app-update"),
            t0 + Duration::from_millis(500),
        );

        assert_ne!(first, second);
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.entries()[0].id, second);
        assert_eq!(store.entries()[0].text.as_ref(), "v0.1.6 ready");
    }

    #[test]
    fn dismiss_is_idempotent_on_leaving_or_unknown_ids() {
        let mut store = ToastStore::default();
        let t0 = Instant::now();
        let id = store.push(Toast::error("Oops"), t0);

        assert!(store.dismiss(id, t0 + Duration::from_millis(10), false));
        assert!(!store.dismiss(id, t0 + Duration::from_millis(20), false));
        assert!(!store.dismiss(999, t0 + Duration::from_millis(20), false));
    }

    #[test]
    fn toast_motion_respects_reduced_motion_and_clamps_progress() {
        let t0 = Instant::now();
        let mid_enter = toast_motion(t0, None, t0 + Duration::from_millis(125), false);
        assert!(mid_enter.animating);
        assert!(mid_enter.entered > 0.0 && mid_enter.entered < 1.0);
        assert_eq!(mid_enter.left, 0.0);

        let settled = toast_motion(t0, None, t0 + Duration::from_millis(300), false);
        assert!(!settled.animating);
        assert!((settled.entered - 1.0).abs() < 1e-4);
        assert_eq!(settled.left, 0.0);

        let leaving = toast_motion(
            t0,
            Some(t0 + Duration::from_millis(400)),
            t0 + Duration::from_millis(480),
            false,
        );
        assert!(leaving.animating);
        assert!(leaving.left > 0.0 && leaving.left < 1.0);

        let reduced = toast_motion(t0, None, t0 + Duration::from_millis(10), true);
        assert!(!reduced.animating);
        assert!((reduced.entered - 1.0).abs() < 1e-4);
        assert_eq!(reduced.left, 0.0);
    }
}
