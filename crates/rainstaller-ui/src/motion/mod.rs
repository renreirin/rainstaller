use std::time::Duration;

use gpui_kit::{
    App,
    base::{Easing, Spring, Transition},
    component::Theme,
    rems,
};

use crate::{platform_win, theme};

/// Fluent 2 motion timings (medium and slow durations).
pub const MOTION_MED_MS: u64 = 167;
pub const MOTION_SLOW_MS: u64 = 250;

/// CSS cubic-bezier timing function sampled at `t` (24-step bisection).
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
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
    cx.set_reduce_motion(effective_reduce_motion(animations_enabled, os_reduced));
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
}
