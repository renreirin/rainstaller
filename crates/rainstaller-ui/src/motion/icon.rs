use std::collections::HashMap;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, Global, IntoElement, Pixels,
    SharedString, Transformation, Window, assets::IconName, component::Icon, div, point,
    prelude::*, px, radians, size,
};

use super::{ease_move, ease_out, ease_overshoot};

/// Maximum tracked icon slots in [`IconMotions`] before oldest entries are pruned.
const MAX_ENTRIES: usize = 512;

/// Declarative Fluent 2 icon micro-motion vocabulary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconMotionKind {
    /// Continuous rotation in degrees along `ease_move`.
    Spin(f32),
    /// There-and-back pendulum rotation in degrees.
    Swing(f32),
    /// There-and-back translation nudge `(dx, dy)` in pixels.
    Nudge(f32, f32),
    /// There-and-back subtle scale pop (`1.0 -> 1.14 -> 1.0`).
    Pop,
    /// Icon-swap entrance pop-in (`0.6 -> overshoot -> 1.0` with fast fade-in).
    Enter,
}

impl IconMotionKind {
    /// Maps an `IconName` to its default hover micro-motion.
    pub fn for_icon(icon: IconName) -> Self {
        match icon {
            IconName::Settings => Self::Spin(-60.0),
            IconName::RefreshCw | IconName::RotateCcw => Self::Spin(-360.0),
            IconName::Trash => Self::Swing(-10.0),
            IconName::Download | IconName::ArrowDownToLine => Self::Nudge(0.0, 2.0),
            IconName::ExternalLink => Self::Nudge(1.5, -1.5),
            IconName::Play => Self::Nudge(1.5, 0.0),
            IconName::FolderOpen => Self::Nudge(0.0, -1.5),
            _ => Self::Pop,
        }
    }

    /// Returns the Fluent 2 playback duration for this micro-motion kind.
    pub fn duration(self) -> Duration {
        match self {
            Self::Spin(deg) if deg.abs() >= 180.0 => Duration::from_millis(620),
            Self::Spin(_) => Duration::from_millis(420),
            Self::Swing(_) => Duration::from_millis(460),
            Self::Nudge(_, _) => Duration::from_millis(420),
            Self::Pop => Duration::from_millis(320),
            Self::Enter => Duration::from_millis(260),
        }
    }

    /// Evaluates the icon transform pose at normalized progress `t` in `[0.0, 1.0]`.
    pub fn pose(self, t: f32) -> IconPose {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Spin(deg) => IconPose {
                scale: 1.0,
                rotation: (deg * ease_move(t)).to_radians(),
                tx: 0.0,
                ty: 0.0,
                alpha: 1.0,
            },
            Self::Swing(deg) => {
                let wave = (PI * ease_out(t)).sin();
                IconPose {
                    scale: 1.0,
                    rotation: (deg * wave).to_radians(),
                    tx: 0.0,
                    ty: 0.0,
                    alpha: 1.0,
                }
            }
            Self::Nudge(dx, dy) => {
                let wave = (PI * ease_out(t)).sin();
                IconPose {
                    scale: 1.0,
                    rotation: 0.0,
                    tx: dx * wave,
                    ty: dy * wave,
                    alpha: 1.0,
                }
            }
            Self::Pop => {
                let wave = (PI * ease_out(t)).sin();
                IconPose {
                    scale: 1.0 + 0.14 * wave,
                    rotation: 0.0,
                    tx: 0.0,
                    ty: 0.0,
                    alpha: 1.0,
                }
            }
            Self::Enter => IconPose {
                scale: 0.6 + 0.4 * ease_overshoot(t),
                rotation: 0.0,
                tx: 0.0,
                ty: 0.0,
                alpha: ease_out((t / 0.5).min(1.0)),
            },
        }
    }
}

/// Sampled SVG transform pose for an animated icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconPose {
    pub scale: f32,
    pub rotation: f32,
    pub tx: f32,
    pub ty: f32,
    pub alpha: f32,
}

impl IconPose {
    pub fn into_transformation(self) -> Transformation {
        Transformation::scale(size(self.scale, self.scale))
            .with_rotation(radians(self.rotation))
            .with_translation(point(px(self.tx), px(self.ty)))
            .with_alpha(self.alpha)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ActiveIconMotion {
    pub plays: u64,
    pub kind: IconMotionKind,
    pub since: Instant,
    pub duration: Duration,
}

struct IconEntry {
    icon: IconName,
    motion: Option<ActiveIconMotion>,
    touch_seq: u64,
}

/// App-wide bounded store tracking hover and icon-swap micro-motions.
#[derive(Default)]
pub struct IconMotions {
    entries: HashMap<SharedString, IconEntry>,
    next_play: u64,
    next_touch: u64,
    still: bool,
}

impl Global for IconMotions {}

impl IconMotions {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    fn alloc_play(&mut self) -> u64 {
        self.next_play = self.next_play.wrapping_add(1);
        self.next_play
    }

    fn alloc_touch(&mut self) -> u64 {
        self.next_touch = self.next_touch.wrapping_add(1);
        self.next_touch
    }

    /// Sets the reduced-motion bypass flag and clears in-flight animations when enabled.
    pub(crate) fn set_still(&mut self, still: bool) {
        self.still = still;
        if still {
            for entry in self.entries.values_mut() {
                entry.motion = None;
            }
        }
    }

    /// Syncs `IconMotions::still` with the active Fluent 2 reduced-motion policy.
    pub(crate) fn sync_reduced_motion(cx: &mut App, reduced: bool) {
        if cx.has_global::<Self>() {
            cx.global_mut::<Self>().set_still(reduced);
        }
    }

    /// Records a pointer-enter hover event for `key`, starting its icon's hover motion once.
    pub(crate) fn record_hover_at(&mut self, key: impl Into<SharedString>, now: Instant) -> bool {
        if self.still {
            return false;
        }
        let key = key.into();
        let Some(icon) = self.entries.get(&key).map(|entry| entry.icon) else {
            return false;
        };
        let plays = self.alloc_play();
        let touch_seq = self.alloc_touch();
        let kind = IconMotionKind::for_icon(icon);
        let duration = kind.duration();
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.touch_seq = touch_seq;
            entry.motion = Some(ActiveIconMotion {
                plays,
                kind,
                since: now,
                duration,
            });
            return true;
        }
        false
    }

    /// Observes `icon` at `key`, starting an `Enter` pop-in on icon swap and returning any
    /// still-active motion. Returns `None` once settled or while reduced motion is active.
    pub(crate) fn sample(
        &mut self,
        key: impl Into<SharedString>,
        icon: IconName,
        now: Instant,
    ) -> Option<ActiveIconMotion> {
        let key = key.into();
        let touch_seq = self.alloc_touch();
        let swapped = self
            .entries
            .get(&key)
            .is_some_and(|entry| entry.icon != icon);

        let swap_motion = if swapped && !self.still {
            let plays = self.alloc_play();
            Some(ActiveIconMotion {
                plays,
                kind: IconMotionKind::Enter,
                since: now,
                duration: IconMotionKind::Enter.duration(),
            })
        } else {
            None
        };

        let result = if let Some(entry) = self.entries.get_mut(&key) {
            entry.touch_seq = touch_seq;
            entry.icon = icon;
            if self.still {
                entry.motion = None;
                None
            } else {
                if let Some(motion) = swap_motion {
                    entry.motion = Some(motion);
                }
                match entry.motion {
                    Some(active)
                        if now.saturating_duration_since(active.since) < active.duration =>
                    {
                        Some(active)
                    }
                    _ => {
                        entry.motion = None;
                        None
                    }
                }
            }
        } else {
            self.entries.insert(
                key,
                IconEntry {
                    icon,
                    motion: None,
                    touch_seq,
                },
            );
            None
        };

        if self.entries.len() > MAX_ENTRIES {
            self.prune(now);
        }
        result
    }

    fn prune(&mut self, now: Instant) {
        while self.entries.len() > MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .filter(|(_, entry)| {
                    entry
                        .motion
                        .is_none_or(|m| now.saturating_duration_since(m.since) >= m.duration)
                })
                .min_by_key(|(_, entry)| entry.touch_seq)
                .or_else(|| self.entries.iter().min_by_key(|(_, entry)| entry.touch_seq))
                .map(|(key, _)| key.clone());
            let Some(victim) = victim else {
                break;
            };
            self.entries.remove(&victim);
        }
    }
}

/// Renders an icon with Fluent 2 hover/swap micro-motion when active, or a plain static
/// `Icon` with zero animation frames when idle, settled, or under reduced motion.
/// Preserves `currentColor` inheritance from the host element.
pub fn moving_icon(
    key: impl Into<SharedString>,
    icon: IconName,
    icon_size: Pixels,
    cx: &mut App,
) -> AnyElement {
    let active = if cx.has_global::<IconMotions>() {
        cx.global_mut::<IconMotions>()
            .sample(key, icon, Instant::now())
    } else {
        None
    };

    let Some(active) = active else {
        return Icon::new(icon).size(icon_size).into_any_element();
    };

    let ActiveIconMotion {
        plays,
        kind,
        since,
        duration,
    } = active;
    Icon::new(icon)
        .size(icon_size)
        .with_animation(
            ElementId::NamedInteger("icon-motion".into(), plays),
            Animation::new(duration),
            move |el, _| {
                let t = if duration.is_zero() {
                    1.0
                } else {
                    (since.elapsed().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
                };
                el.transform(kind.pose(t).into_transformation())
            },
        )
        .into_any_element()
}

/// Declarative `IntoElement` wrapper around [`moving_icon`] for builder helpers without `&mut App`.
#[derive(IntoElement)]
pub(crate) struct MovingIcon {
    key: SharedString,
    icon: IconName,
    size: Pixels,
}

impl MovingIcon {
    pub(crate) fn new(key: impl Into<SharedString>, icon: IconName, size: Pixels) -> Self {
        Self {
            key: key.into(),
            icon,
            size,
        }
    }
}

impl RenderOnce for MovingIcon {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        moving_icon(self.key, self.icon, self.size, cx)
    }
}

/// Full-bounds transparent hover listener placed inside a `.relative()` host control.
/// Uses `HitboxBehavior::Normal` so clicks, focus, and tooltips pass through untouched.
pub fn icon_probe(key: impl Into<SharedString>) -> impl IntoElement {
    let key: SharedString = key.into();
    let id = SharedString::from(format!("icon-probe-{key}"));
    div()
        .id(id)
        .absolute()
        .inset_0()
        .on_hover(move |hovered, window, cx| {
            if *hovered
                && !cx.reduce_motion()
                && cx.has_global::<IconMotions>()
                && cx
                    .global_mut::<IconMotions>()
                    .record_hover_at(key.clone(), Instant::now())
            {
                window.refresh();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_motion_mapping_assigns_expected_vocab() {
        assert_eq!(
            IconMotionKind::for_icon(IconName::Settings),
            IconMotionKind::Spin(-60.0)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::Settings).duration(),
            Duration::from_millis(420)
        );

        assert_eq!(
            IconMotionKind::for_icon(IconName::RefreshCw),
            IconMotionKind::Spin(-360.0)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::RefreshCw).duration(),
            Duration::from_millis(620)
        );

        assert_eq!(
            IconMotionKind::for_icon(IconName::Trash),
            IconMotionKind::Swing(-10.0)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::Trash).duration(),
            Duration::from_millis(460)
        );

        for dl in [IconName::Download, IconName::ArrowDownToLine] {
            assert_eq!(
                IconMotionKind::for_icon(dl),
                IconMotionKind::Nudge(0.0, 2.0)
            );
            assert_eq!(
                IconMotionKind::for_icon(dl).duration(),
                Duration::from_millis(420)
            );
        }

        assert_eq!(
            IconMotionKind::for_icon(IconName::ExternalLink),
            IconMotionKind::Nudge(1.5, -1.5)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::ExternalLink).duration(),
            Duration::from_millis(420)
        );

        assert_eq!(
            IconMotionKind::for_icon(IconName::Play),
            IconMotionKind::Nudge(1.5, 0.0)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::Play).duration(),
            Duration::from_millis(420)
        );

        assert_eq!(
            IconMotionKind::for_icon(IconName::FolderOpen),
            IconMotionKind::Nudge(0.0, -1.5)
        );
        assert_eq!(
            IconMotionKind::for_icon(IconName::FolderOpen).duration(),
            Duration::from_millis(420)
        );

        for fallback in [IconName::House, IconName::Close] {
            assert_eq!(IconMotionKind::for_icon(fallback), IconMotionKind::Pop);
            assert_eq!(
                IconMotionKind::for_icon(fallback).duration(),
                Duration::from_millis(320)
            );
        }
    }

    #[test]
    fn hover_plays_once_and_returns_none_after_duration() {
        let mut motions = IconMotions::default();
        let t0 = Instant::now();

        assert!(
            motions
                .sample("nav-settings", IconName::Settings, t0)
                .is_none()
        );
        assert!(motions.record_hover_at("nav-settings", t0));

        let mid = motions
            .sample(
                "nav-settings",
                IconName::Settings,
                t0 + Duration::from_millis(120),
            )
            .expect("hover motion active within duration");
        assert_eq!(mid.kind, IconMotionKind::Spin(-60.0));
        assert_eq!(mid.duration, Duration::from_millis(420));

        // Settled at/after duration and stays None on subsequent re-renders.
        assert!(
            motions
                .sample(
                    "nav-settings",
                    IconName::Settings,
                    t0 + Duration::from_millis(420),
                )
                .is_none()
        );
        assert!(
            motions
                .sample(
                    "nav-settings",
                    IconName::Settings,
                    t0 + Duration::from_secs(2),
                )
                .is_none()
        );
    }

    #[test]
    fn icon_swap_triggers_enter_overshoot_automatically() {
        let mut motions = IconMotions::default();
        let t0 = Instant::now();

        assert!(
            motions
                .sample("folder-pick", IconName::FolderOpen, t0)
                .is_none()
        );

        let t1 = t0 + Duration::from_millis(50);
        let active = motions
            .sample("folder-pick", IconName::Pencil, t1)
            .expect("icon swap starts Enter motion");
        assert_eq!(active.kind, IconMotionKind::Enter);
        assert_eq!(active.duration, Duration::from_millis(260));

        let start = active.kind.pose(0.0);
        assert!((start.scale - 0.6).abs() < 1e-4);
        assert!(start.alpha.abs() < 1e-4);

        let peak_scale = (1..20)
            .map(|step| active.kind.pose(step as f32 / 20.0).scale)
            .fold(0.0_f32, f32::max);
        assert!(
            peak_scale > 1.0,
            "expected Enter scale overshoot > 1.0, got {peak_scale}"
        );

        let half = active.kind.pose(0.5);
        assert!((half.alpha - 1.0).abs() < 1e-3);

        let end = active.kind.pose(1.0);
        assert!((end.scale - 1.0).abs() < 1e-4);
        assert!((end.alpha - 1.0).abs() < 1e-4);

        assert!(
            motions
                .sample(
                    "folder-pick",
                    IconName::Pencil,
                    t1 + Duration::from_millis(260)
                )
                .is_none()
        );
    }

    #[test]
    fn reduced_motion_still_flag_suppresses_hover_and_swap() {
        let mut motions = IconMotions::default();
        let t0 = Instant::now();
        motions.set_still(true);

        assert!(motions.sample("btn", IconName::RefreshCw, t0).is_none());
        assert!(!motions.record_hover_at("btn", t0));
        assert!(
            motions
                .sample("btn", IconName::RefreshCw, t0 + Duration::from_millis(10))
                .is_none()
        );
        assert!(
            motions
                .sample("btn", IconName::Close, t0 + Duration::from_millis(20))
                .is_none()
        );

        // Enabling still mid-flight cancels active motion immediately.
        motions.set_still(false);
        assert!(motions.record_hover_at("btn", t0 + Duration::from_millis(30)));
        assert!(
            motions
                .sample("btn", IconName::Close, t0 + Duration::from_millis(40))
                .is_some()
        );
        motions.set_still(true);
        assert!(
            motions
                .sample("btn", IconName::Close, t0 + Duration::from_millis(50))
                .is_none()
        );
    }

    #[test]
    fn icon_motions_prunes_beyond_512_entries() {
        let mut motions = IconMotions::default();
        let t0 = Instant::now();

        for i in 0..600 {
            let key = SharedString::from(format!("icon-key-{i}"));
            let _ = motions.sample(key, IconName::House, t0 + Duration::from_millis(i));
            assert!(
                motions.len() <= 512,
                "exceeded 512 cap at insert {i}: {}",
                motions.len()
            );
        }
        assert_eq!(motions.len(), 512);
    }

    #[test]
    fn poses_and_end_to_end_hover_swap_reduced_motion_lifecycle() {
        // Verify Spin, Swing, Nudge, and Pop curves hit exact endpoints and mid-flight peaks.
        let spin_end = IconMotionKind::Spin(-360.0).pose(1.0);
        assert!((spin_end.rotation + std::f32::consts::TAU).abs() < 1e-3);
        let _ = spin_end.into_transformation();

        let swing_mid = IconMotionKind::Swing(-10.0).pose(0.25);
        assert!(swing_mid.rotation < 0.0);
        assert!(IconMotionKind::Swing(-10.0).pose(1.0).rotation.abs() < 1e-3);

        let nudge_mid = IconMotionKind::Nudge(1.5, -1.5).pose(0.25);
        assert!(nudge_mid.tx > 0.0 && nudge_mid.ty < 0.0);
        let nudge_end = IconMotionKind::Nudge(1.5, -1.5).pose(1.0);
        assert!(nudge_end.tx.abs() < 1e-3 && nudge_end.ty.abs() < 1e-3);

        let pop_mid = IconMotionKind::Pop.pose(0.25);
        assert!(pop_mid.scale > 1.0);
        assert!((IconMotionKind::Pop.pose(1.0).scale - 1.0).abs() < 1e-3);

        // End-to-end hover -> swap -> reduced-motion toggle -> resume lifecycle.
        let mut motions = IconMotions::default();
        let t0 = Instant::now();
        assert!(
            motions
                .sample("hdr-update-all", IconName::ArrowDownToLine, t0)
                .is_none()
        );

        assert!(motions.record_hover_at("hdr-update-all", t0 + Duration::from_millis(10)));
        let hover = motions
            .sample(
                "hdr-update-all",
                IconName::ArrowDownToLine,
                t0 + Duration::from_millis(50),
            )
            .expect("hover motion active");
        assert_eq!(hover.kind, IconMotionKind::Nudge(0.0, 2.0));

        // Swapping ArrowDownToLine -> Close starts a new Enter play with incremented play id.
        let swap = motions
            .sample(
                "hdr-update-all",
                IconName::Close,
                t0 + Duration::from_millis(80),
            )
            .expect("swap triggers Enter");
        assert_eq!(swap.kind, IconMotionKind::Enter);
        assert!(swap.plays > hover.plays);

        // Turning reduced motion on clears in-flight motion and blocks new hovers/swaps.
        motions.set_still(true);
        assert!(
            motions
                .sample(
                    "hdr-update-all",
                    IconName::Close,
                    t0 + Duration::from_millis(100),
                )
                .is_none()
        );
        assert!(!motions.record_hover_at("hdr-update-all", t0 + Duration::from_millis(110)));

        // Turning reduced motion back off restores hover playback cleanly.
        motions.set_still(false);
        assert!(motions.record_hover_at("hdr-update-all", t0 + Duration::from_millis(120)));
        let resumed = motions
            .sample(
                "hdr-update-all",
                IconName::Close,
                t0 + Duration::from_millis(150),
            )
            .expect("hover works again after reduced motion disabled");
        assert_eq!(resumed.kind, IconMotionKind::Pop);
    }
}
