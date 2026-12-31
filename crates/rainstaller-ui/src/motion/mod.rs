pub(crate) mod icon;

use std::time::{Duration, Instant};

use gpui_kit::{
    App, Styled, Window,
    base::{Easing, Spring, Transition},
    component::Theme,
    px, rems,
};

use crate::{platform_win, theme};

/// Unified Fluent 2 motion durations (ms).
#[allow(dead_code)]
pub const FAST_MS: u64 = 120;
pub const MENU_MS: u64 = 150;
pub const BASE_MS: u64 = 180;
pub const SLOW_MS: u64 = 250;
#[allow(dead_code)]
pub const EXIT_MS: u64 = 120;

/// Fluent 2 entrance travel distances (px) and Home card stagger timings (ms).
pub const NUDGE_PX: f32 = 4.0;
pub const SLIDE_PX: f32 = 8.0;
pub const HOME_STAGGER_STEP_MS: u64 = 40;
pub const HOME_STAGGER_CAP_MS: u64 = 240;

/// Fluent 2 motion timings (medium and slow durations).
pub const MOTION_MED_MS: u64 = 167;
pub const MOTION_SLOW_MS: u64 = SLOW_MS;

/// CSS cubic-bezier timing function sampled at `t` (24-step bisection).
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if curve(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve(y1, y2, (low + high) / 2.0)
}

/// Fluent decelerating entrance curve.
pub fn ease_out(t: f32) -> f32 {
    bezier(0.1, 0.9, 0.2, 1.0, t)
}

/// Fluent 2 accelerating exit curve.
pub fn ease_in(t: f32) -> f32 {
    bezier(0.7, 0.0, 1.0, 0.5, t)
}

/// Fluent curve for things moving between two places (pill, nav indicator, switch thumb).
pub fn ease_move(t: f32) -> f32 {
    bezier(0.33, 0.0, 0.1, 1.0, t)
}

/// Unclamped overshoot curve (`0.34, 1.56, 0.64, 1.0`) for expressive accents.
pub fn ease_overshoot(t: f32) -> f32 {
    bezier(0.34, 1.56, 0.64, 1.0, t)
}

/// Stagger delay for Home card `index`, capped at `HOME_STAGGER_CAP_MS` (`240ms`).
pub const fn stagger_delay_ms(index: usize) -> u64 {
    let raw = (index as u64).saturating_mul(HOME_STAGGER_STEP_MS);
    if raw > HOME_STAGGER_CAP_MS {
        HOME_STAGGER_CAP_MS
    } else {
        raw
    }
}

/// Anti-replay entrance cue that animates only after `fire` and stops once settled.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MotionCue {
    serial: u64,
    fired_at: Option<Instant>,
}

impl MotionCue {
    pub const fn new() -> Self {
        Self {
            serial: 0,
            fired_at: None,
        }
    }

    #[allow(dead_code)]
    pub const fn serial(&self) -> u64 {
        self.serial
    }

    pub fn fire(&mut self, now: Instant) {
        self.serial = self.serial.wrapping_add(1);
        self.fired_at = Some(now);
    }

    pub fn sample(
        &self,
        now: Instant,
        duration: Duration,
        delay: Duration,
        reduced: bool,
    ) -> (f32, bool) {
        if reduced {
            return (1.0, false);
        }
        let Some(fired_at) = self.fired_at else {
            return (1.0, false);
        };
        let elapsed = now.saturating_duration_since(fired_at);
        if elapsed < delay {
            return (0.0, true);
        }
        let active = elapsed - delay;
        if duration.is_zero() || active >= duration {
            return (1.0, false);
        }
        let raw = (active.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0);
        (ease_out(raw), true)
    }

    pub fn apply_slide_fade<E: Styled>(
        &self,
        el: E,
        duration: Duration,
        delay: Duration,
        slide_y_px: f32,
        window: &mut Window,
        cx: &App,
    ) -> E {
        let (eased, animating) = self.sample(Instant::now(), duration, delay, cx.reduce_motion());
        if !animating {
            return el;
        }
        window.request_animation_frame();
        el.relative()
            .top(px(slide_y_px * (1.0 - eased)))
            .opacity(eased)
    }
}

/// A transition of `ms` milliseconds on one of the Fluent curves above.
pub fn fluent(ms: u64, curve: fn(f32) -> f32) -> Transition {
    Transition::new(Duration::from_millis(ms)).ease(curve)
}

/// Fluent medium transition (`167ms` ease-out) for fades, switches, and quick feedback.
pub fn transition_med() -> Transition {
    fluent(MOTION_MED_MS, ease_out)
}

/// Fluent slow transition (`250ms` ease-move) for sliding pills, nav indicators, and panes;
/// collapses to zero duration when reduced motion is active.
pub fn transition_slow(cx: &App) -> Transition {
    Transition::new(if cx.reduce_motion() {
        Duration::ZERO
    } else {
        Duration::from_millis(MOTION_SLOW_MS)
    })
    .ease(ease_move)
}

/// Returns `true` when motion should snap immediately (toggle off or OS reduced motion).
pub fn effective_reduce_motion(animations_enabled: bool, os_reduced: bool) -> bool {
    !animations_enabled || os_reduced
}

pub(crate) fn configure_motion_tokens(theme: &mut Theme) {
    let ease_enter =
        Easing::cubic_bezier(0.1, 0.9, 0.2, 1.0).expect("static ease-enter curve is valid");
    let ease_exit =
        Easing::cubic_bezier(0.7, 0.0, 1.0, 0.5).expect("static ease-exit curve is valid");
    let ease_move =
        Easing::cubic_bezier(0.33, 0.0, 0.1, 1.0).expect("static ease-move curve is valid");
    theme.motion.duration_fast = Duration::from_millis(MOTION_MED_MS);
    theme.motion.duration_normal = Duration::from_millis(MOTION_MED_MS);
    theme.motion.duration_slow = Duration::from_millis(MOTION_SLOW_MS);
    theme.motion.easing_enter = ease_enter;
    theme.motion.easing_exit = ease_exit;
    theme.motion.easing_move = ease_move;
    theme.motion.spring_control =
        Spring::new(Duration::from_millis(MOTION_MED_MS)).with_damping(1.0);
    theme.motion.spring_move = Spring::new(Duration::from_millis(MOTION_SLOW_MS))
        .with_damping(1.0)
        .with_epsilon(0.1);
    theme.motion.distance_short = rems(0.25);
}

/// Apply Fluent 2 motion policy and reduced-motion flag using a pre-read OS flag,
/// preserving custom scrollbars.
pub fn apply_motion_policy_with(animations_enabled: bool, os_reduced: bool, cx: &mut App) {
    let reduced = effective_reduce_motion(animations_enabled, os_reduced);
    cx.set_reduce_motion(reduced);
    icon::IconMotions::sync_reduced_motion(cx, reduced);
    Theme::update(cx, configure_motion_tokens);
    theme::style_library_scrollbars(theme::shell_palette(cx).is_dark, cx);
}

/// Apply Fluent 2 motion policy and reduced-motion flag, preserving custom scrollbars.
/// Returns whether Windows currently prefers reduced motion.
pub fn apply_motion_policy(animations_enabled: bool, cx: &mut App) -> bool {
    let os_reduced = platform_win::system_prefers_reduced_motion();
    apply_motion_policy_with(animations_enabled, os_reduced, cx);
    os_reduced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_hit_endpoints_and_increase_monotonically() {
        for curve in [ease_out, ease_move] {
            assert!(curve(0.0).abs() < 1e-3);
            assert!((curve(1.0) - 1.0).abs() < 1e-3);
            let mut prev = -0.001;
            for step in 0..=20 {
                let val = curve(step as f32 / 20.0);
                assert!(val >= prev, "non-monotonic at step {step}: {val} < {prev}");
                prev = val;
            }
        }
    }

    #[test]
    fn effective_reduce_motion_honors_toggle_and_bounds() {
        assert!(effective_reduce_motion(false, false));
        assert!(effective_reduce_motion(false, true));
        assert!(effective_reduce_motion(true, true));
        assert!(!effective_reduce_motion(true, false));
        assert_eq!(MOTION_MED_MS, 167);
        assert_eq!(MOTION_SLOW_MS, 250);
    }

    #[test]
    fn motion_cue_does_not_animate_before_fire_or_after_settle() {
        let mut cue = MotionCue::new();
        let t0 = std::time::Instant::now();
        let dur = Duration::from_millis(BASE_MS);
        let delay = Duration::from_millis(40);

        assert_eq!(cue.serial(), 0);
        assert_eq!(cue.sample(t0, dur, Duration::ZERO, false), (1.0, false));
        assert_eq!(cue.sample(t0, dur, delay, false), (1.0, false));

        cue.fire(t0);
        assert_eq!(cue.serial(), 1);
        assert_eq!(
            cue.sample(t0 + delay + dur, dur, delay, false),
            (1.0, false)
        );
        assert_eq!(
            cue.sample(t0 + delay + dur + Duration::from_secs(5), dur, delay, false),
            (1.0, false)
        );
    }

    #[test]
    fn motion_cue_snaps_immediately_when_reduced_motion_enabled() {
        let mut cue = MotionCue::new();
        let t0 = std::time::Instant::now();
        let dur = Duration::from_millis(BASE_MS);
        let delay = Duration::from_millis(80);
        cue.fire(t0);

        assert_eq!(cue.sample(t0, dur, Duration::ZERO, true), (1.0, false));
        assert_eq!(cue.sample(t0, dur, delay, true), (1.0, false));
    }

    #[test]
    fn motion_cue_respects_delay_and_caps_home_stagger_at_240ms() {
        assert_eq!(stagger_delay_ms(0), 0);
        assert_eq!(stagger_delay_ms(3), 120);
        assert_eq!(stagger_delay_ms(6), 240);
        assert_eq!(stagger_delay_ms(12), 240);

        let mut cue = MotionCue::new();
        let t0 = std::time::Instant::now();
        let dur = Duration::from_millis(BASE_MS);
        let delay = Duration::from_millis(stagger_delay_ms(3));
        cue.fire(t0);

        assert_eq!(cue.sample(t0, dur, delay, false), (0.0, true));
        assert_eq!(
            cue.sample(t0 + Duration::from_millis(119), dur, delay, false),
            (0.0, true)
        );

        let mut prev = -0.001_f32;
        for step in 1..10 {
            let offset = Duration::from_millis(BASE_MS * step / 10);
            let (val, animating) = cue.sample(t0 + delay + offset, dur, delay, false);
            assert!(animating, "expected animating at step {step}");
            assert!(val > prev && val < 1.0, "step {step}: {val} vs {prev}");
            prev = val;
        }

        assert_eq!(
            cue.sample(t0 + delay + dur, dur, delay, false),
            (1.0, false)
        );
    }

    #[test]
    fn ease_overshoot_peaks_above_one_and_settles_at_one() {
        assert_eq!(ease_overshoot(0.0), 0.0);
        assert_eq!(ease_overshoot(1.0), 1.0);
        let peak = (1..20)
            .map(|step| ease_overshoot(step as f32 / 20.0))
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.0, "expected overshoot peak > 1.0, got {peak}");
    }
}
