#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::{
    App, Context, Div, FontFallbacks, FontFeatures, FontWeight, Global, Hsla, IntoElement, Pixels,
    Refineable as _, Render, Rgba, Stateful, StyleRefinement, Styled as _, Window,
    WindowBackgroundAppearance,
    base::{
        Easing, Root, RootPlugin, ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme,
        Spring, Transition,
    },
    component::{Theme, ThemeMode},
    div, px, relative, rems, rgb, white,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Fluent 2 corner radii.
pub const RADIUS_CONTROL: Pixels = px(4.0);
pub const RADIUS_SEGMENT_PILL: Pixels = px(5.0);
pub const RADIUS_CARD: Pixels = px(6.0);
pub const RADIUS_SURFACE: Pixels = px(8.0);
pub const RADIUS_PILL: Pixels = px(13.0);
pub const RADIUS_SEGMENT_TRACK: Pixels = px(6.0);
pub const RADIUS_SEGMENT_ITEM: Pixels = px(4.0);

/// Emphasis weight for names, headings, and navigation.
/// Medium (500) keeps Segoe UI Variable and CJK fallbacks crisp instead of over-bolding.
pub const LABEL_WEIGHT: FontWeight = FontWeight::MEDIUM;

/// Accent opacity tinting a selected list row.
pub const SELECTED_TINT: f32 = 0.15;

pub const SANS_FONT: &str = "Segoe UI Variable Text";
pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
pub const MONO_FONT: &str = "Cascadia Mono";

/// Fluent 2 motion timings (medium and slow durations).
pub const MOTION_MED_MS: u64 = 167;
pub const MOTION_SLOW_MS: u64 = 250;

/// Minimum Windows 11 build (22H2) that supports `DWMWA_SYSTEMBACKDROP_TYPE` Mica materials.
pub const WIN11_22H2_BUILD: u32 = 22621;

/// Returns `true` when the given Windows OS build supports DWM system backdrop materials (Win11 22H2+).
pub fn supports_mica_backdrop(os_build: u32) -> bool {
    os_build >= WIN11_22H2_BUILD
}

/// Resolve the effective backdrop mode supported on `os_build`, falling back to `Solid` when Mica is unavailable.
pub fn resolve_requested_backdrop(mode: BackdropMode, os_build: u32) -> BackdropMode {
    match mode {
        BackdropMode::Mica | BackdropMode::MicaAlt if supports_mica_backdrop(os_build) => mode,
        _ => BackdropMode::Solid,
    }
}

/// Resolve the requested backdrop mode against the running operating system's capabilities.
pub fn resolve_supported_backdrop(mode: BackdropMode) -> BackdropMode {
    resolve_requested_backdrop(mode, current_os_build())
}

/// Uniform DWM client-frame margin (`-1` for Mica sheet-of-glass, `0` for Solid or unsupported builds).
pub fn backdrop_frame_margin(mode: BackdropMode, os_build: u32) -> i32 {
    match resolve_requested_backdrop(mode, os_build) {
        BackdropMode::Mica | BackdropMode::MicaAlt => -1,
        BackdropMode::Solid => 0,
    }
}

/// Snapshot of live OS appearance settings monitored for runtime synchronization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsAppearanceSnapshot {
    pub system_is_dark: bool,
    pub accent_argb: Option<u32>,
    pub prefers_reduced_motion: bool,
}

impl OsAppearanceSnapshot {
    /// Pack into a lossless `u64` for lock-free, allocation-free change detection in the Win32 subclass.
    pub fn pack(self) -> u64 {
        let argb = u64::from(self.accent_argb.unwrap_or(0));
        let has_accent = u64::from(self.accent_argb.is_some()) << 32;
        let dark = u64::from(self.system_is_dark) << 33;
        let reduced = u64::from(self.prefers_reduced_motion) << 34;
        argb | has_accent | dark | reduced
    }
}

/// Minimal set of appearance updates required after an OS appearance broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppearanceSyncPlan {
    pub resolved_is_dark: bool,
    pub backdrop_changed: bool,
    pub theme_changed: bool,
    pub motion_changed: bool,
}

impl AppearanceSyncPlan {
    pub fn any_changed(self) -> bool {
        self.backdrop_changed || self.theme_changed || self.motion_changed
    }
}

/// Compute which appearance layers must update when OS settings change, preserving explicit Light/Dark overrides.
pub fn plan_os_appearance_sync(
    prev: OsAppearanceSnapshot,
    next: OsAppearanceSnapshot,
    theme_pref: ThemePreference,
) -> AppearanceSyncPlan {
    let prev_dark = theme_pref.resolve_dark(prev.system_is_dark);
    let resolved_is_dark = theme_pref.resolve_dark(next.system_is_dark);
    let dark_changed = prev_dark != resolved_is_dark;
    let accent_changed = prev.accent_argb != next.accent_argb;
    let motion_changed = prev.prefers_reduced_motion != next.prefers_reduced_motion;

    AppearanceSyncPlan {
        resolved_is_dark,
        backdrop_changed: dark_changed,
        theme_changed: dark_changed || accent_changed,
        motion_changed,
    }
}

/// Native Windows 11 backdrop material mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BackdropMode {
    #[default]
    Mica,
    MicaAlt,
    Solid,
}

impl BackdropMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mica => "Mica",
            Self::MicaAlt => "Mica Alt",
            Self::Solid => "Solid",
        }
    }

    pub fn window_background(self) -> WindowBackgroundAppearance {
        match self {
            Self::Mica => WindowBackgroundAppearance::MicaBackdrop,
            Self::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
            Self::Solid => WindowBackgroundAppearance::Opaque,
        }
    }
}

impl From<rainstaller_core::Backdrop> for BackdropMode {
    fn from(value: rainstaller_core::Backdrop) -> Self {
        match value {
            rainstaller_core::Backdrop::Mica => Self::Mica,
            rainstaller_core::Backdrop::MicaAlt => Self::MicaAlt,
            rainstaller_core::Backdrop::Solid => Self::Solid,
        }
    }
}

impl From<BackdropMode> for rainstaller_core::Backdrop {
    fn from(value: BackdropMode) -> Self {
        match value {
            BackdropMode::Mica => Self::Mica,
            BackdropMode::MicaAlt => Self::MicaAlt,
            BackdropMode::Solid => Self::Solid,
        }
    }
}

/// User theme preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl From<rainstaller_core::Theme> for ThemePreference {
    fn from(value: rainstaller_core::Theme) -> Self {
        match value {
            rainstaller_core::Theme::System => Self::System,
            rainstaller_core::Theme::Light => Self::Light,
            rainstaller_core::Theme::Dark => Self::Dark,
        }
    }
}

impl From<ThemePreference> for rainstaller_core::Theme {
    fn from(value: ThemePreference) -> Self {
        match value {
            ThemePreference::System => Self::System,
            ThemePreference::Light => Self::Light,
            ThemePreference::Dark => Self::Dark,
        }
    }
}

impl ThemePreference {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn resolve_dark(self, system_is_dark: bool) -> bool {
        match self {
            Self::System => system_is_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// Equal-width tabular numerals for counters, versions, sizes, and ETAs.
pub fn tabular() -> FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES
        .get_or_init(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
        .clone()
}

const SCROLLBAR_TRACK_WIDTH: f32 = 10.0;
const SCROLLBAR_MIN_THUMB: f32 = 17.0;

const INTERFACE_FONT_FALLBACKS: &[&str] = &[
    "Segoe UI",
    "Microsoft YaHei UI",
    "Yu Gothic UI",
    "Meiryo UI",
    "Meiryo",
    "Malgun Gothic",
    "Microsoft JhengHei UI",
    "Microsoft JhengHei",
    "Segoe UI Symbol",
    "Arial",
    "Tahoma",
    "Leelawadee UI",
    "Nirmala UI",
    "Myanmar Text",
    "Microsoft Himalaya",
    "Ebrima",
    "MV Boli",
    "Segoe UI Historic",
];

/// Interface fallback families covering Latin, CJK, symbols, and regional Windows scripts.
pub fn font_fallbacks() -> FontFallbacks {
    static FALLBACKS: OnceLock<FontFallbacks> = OnceLock::new();
    FALLBACKS
        .get_or_init(|| {
            FontFallbacks::from_fonts(
                INTERFACE_FONT_FALLBACKS
                    .iter()
                    .map(|family| (*family).to_string())
                    .collect(),
            )
        })
        .clone()
}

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

/// Premultiplied sRGB interpolation including alpha.
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let t = t.clamp(0.0, 1.0);
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= 0.0 {
        return Hsla::transparent_black();
    }
    let channel = |x: f32, y: f32| (x * a.a + (y * b.a - x * a.a) * t) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
    .into()
}

/// Alpha laid over `under` to produce `over` (used for the 1px Fluent bottom bevel).
pub fn remainder(under: Hsla, over: Hsla) -> Hsla {
    Hsla {
        a: (1.0 - (1.0 - over.a) / (1.0 - under.a)).clamp(0.0, 1.0),
        ..over
    }
}

fn rgbf(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
    .into()
}

/// Fluent 2 translucent palette tokens across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellPalette {
    pub is_dark: bool,
    pub ink: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub window_bg: Hsla,
    /// Transparent over Mica / Mica Alt; `window_bg` over Solid.
    pub chrome_bg: Hsla,
    /// Translucent card / workspace surface (`layer` token).
    pub layer: Hsla,
    /// Raised translucent mark / capsule / icon tile (`layer-strong` token).
    pub layer_strong: Hsla,
    /// Opaque flyout / dialog surface so shadows never darken through it.
    pub flyout: Hsla,
    pub scrim: Hsla,
    pub stroke: Hsla,
    pub stroke_strong: Hsla,
    /// Bottom bevel overlaid on `stroke` so combined alpha matches `stroke_strong`.
    pub control_edge: Hsla,
    pub control_face: Hsla,
    pub control_hover: Hsla,
    pub control_checked: Hsla,
    pub hover: Hsla,
    pub hover_strong: Hsla,
    pub press: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub selected_bg: Hsla,
    pub accent_soft_bg: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub on_danger: Hsla,
    pub badge_neutral_bg: Hsla,
    pub badge_neutral_fg: Hsla,
    pub badge_success_bg: Hsla,
    pub badge_success_fg: Hsla,
    pub badge_warning_bg: Hsla,
    pub badge_warning_fg: Hsla,
    pub badge_danger_bg: Hsla,
    pub badge_danger_fg: Hsla,
    pub banner_warning_bg: Hsla,
    pub banner_warning_border: Hsla,
    pub banner_warning_fg: Hsla,
    pub banner_danger_bg: Hsla,
    pub banner_danger_border: Hsla,
    pub banner_danger_fg: Hsla,
}

impl Global for ShellPalette {}

impl ShellPalette {
    pub fn resolve(is_dark: bool, backdrop: BackdropMode, accent: Hsla) -> Self {
        let is_mica = !matches!(backdrop, BackdropMode::Solid);
        let badge_alpha = if is_dark { 0.14 } else { 0.11 };
        let banner_border_alpha = 0.28;

        if is_dark {
            let window_bg: Hsla = rgb(0x202020).into();
            let stroke = rgbf(255, 255, 255, 0.07);
            let stroke_strong = rgbf(255, 255, 255, 0.12);
            let layer_strong = rgbf(255, 255, 255, 0.06);
            let muted: Hsla = rgb(0xa9adbb).into();
            let success: Hsla = rgb(0x4fd18b).into();
            let warning: Hsla = rgb(0xf4b446).into();
            let danger: Hsla = rgb(0xff6a5c).into();
            let on_accent: Hsla = if accent.l > 0.56 {
                rgb(0x00213b).into()
            } else {
                white()
            };

            Self {
                is_dark: true,
                ink: rgb(0xf1f2f6).into(),
                muted,
                faint: rgb(0x6f7384).into(),
                window_bg,
                chrome_bg: if is_mica {
                    Hsla::transparent_black()
                } else {
                    window_bg
                },
                layer: rgbf(255, 255, 255, 0.035),
                layer_strong,
                flyout: rgb(0x282930).into(),
                scrim: rgbf(0, 0, 0, 0.45),
                stroke,
                stroke_strong,
                control_edge: remainder(stroke, stroke_strong),
                control_face: rgbf(255, 255, 255, 0.06),
                control_hover: rgbf(255, 255, 255, 0.085),
                control_checked: rgbf(255, 255, 255, 0.12),
                hover: rgbf(255, 255, 255, 0.045),
                hover_strong: rgbf(255, 255, 255, 0.08),
                press: rgbf(255, 255, 255, 0.03),
                accent,
                on_accent,
                selected_bg: accent.opacity(SELECTED_TINT),
                accent_soft_bg: accent.opacity(0.14),
                success,
                warning,
                danger,
                on_danger: rgb(0x2a0400).into(),
                badge_neutral_bg: layer_strong,
                badge_neutral_fg: muted,
                badge_success_bg: success.opacity(badge_alpha),
                badge_success_fg: success,
                badge_warning_bg: warning.opacity(badge_alpha),
                badge_warning_fg: warning,
                badge_danger_bg: danger.opacity(badge_alpha),
                badge_danger_fg: danger,
                banner_warning_bg: warning.opacity(badge_alpha),
                banner_warning_border: warning.opacity(banner_border_alpha),
                banner_warning_fg: warning,
                banner_danger_bg: danger.opacity(badge_alpha),
                banner_danger_border: danger.opacity(banner_border_alpha),
                banner_danger_fg: danger,
            }
        } else {
            let window_bg: Hsla = rgb(0xf3f3f3).into();
            let stroke = rgbf(0, 0, 0, 0.075);
            let stroke_strong = rgbf(0, 0, 0, 0.14);
            let layer_strong = rgbf(255, 255, 255, 0.78);
            let muted: Hsla = rgb(0x5b5f6d).into();
            let success: Hsla = rgb(0x1f9d55).into();
            let warning: Hsla = rgb(0xc27a00).into();
            let danger: Hsla = rgb(0xc42b1c).into();

            Self {
                is_dark: false,
                ink: rgb(0x1b1c22).into(),
                muted,
                faint: rgb(0x8e92a0).into(),
                window_bg,
                chrome_bg: if is_mica {
                    Hsla::transparent_black()
                } else {
                    window_bg
                },
                layer: rgbf(255, 255, 255, 0.50),
                layer_strong,
                flyout: rgb(0xfafafc).into(),
                scrim: rgbf(0, 0, 0, 0.28),
                stroke,
                stroke_strong,
                control_edge: remainder(stroke, stroke_strong),
                control_face: rgbf(255, 255, 255, 0.72),
                control_hover: rgbf(250, 250, 250, 0.55),
                control_checked: rgb(0xffffff).into(),
                hover: rgbf(0, 0, 0, 0.04),
                hover_strong: rgbf(0, 0, 0, 0.06),
                press: rgbf(0, 0, 0, 0.07),
                accent,
                on_accent: white(),
                selected_bg: accent.opacity(SELECTED_TINT),
                accent_soft_bg: accent.opacity(0.11),
                success,
                warning,
                danger,
                on_danger: white(),
                badge_neutral_bg: layer_strong,
                badge_neutral_fg: muted,
                badge_success_bg: success.opacity(badge_alpha),
                badge_success_fg: success,
                badge_warning_bg: warning.opacity(badge_alpha),
                badge_warning_fg: warning,
                badge_danger_bg: danger.opacity(badge_alpha),
                badge_danger_fg: danger,
                banner_warning_bg: warning.opacity(badge_alpha),
                banner_warning_border: warning.opacity(banner_border_alpha),
                banner_warning_fg: warning,
                banner_danger_bg: danger.opacity(badge_alpha),
                banner_danger_border: danger.opacity(banner_border_alpha),
                banner_danger_fg: danger,
            }
        }
    }
}

/// Read the active `ShellPalette` global, falling back to a solid Fluent palette if unset.
pub fn shell_palette(cx: &App) -> ShellPalette {
    cx.try_global::<ShellPalette>().copied().unwrap_or_else(|| {
        let is_dark = cx
            .try_global::<Theme>()
            .is_none_or(|theme| matches!(theme.mode, ThemeMode::Dark));
        ShellPalette::resolve(is_dark, BackdropMode::Solid, fallback_accent(is_dark))
    })
}

fn fallback_accent(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x4cc2ff).into()
    } else {
        rgb(0x0067c0).into()
    }
}

/// Convert a Windows `DwmGetColorizationColor` ARGB value into opaque `Hsla`.
pub fn parse_accent_argb(argb: u32) -> Hsla {
    let r = ((argb >> 16) & 0xff) as f32 / 255.0;
    let g = ((argb >> 8) & 0xff) as f32 / 255.0;
    let b = (argb & 0xff) as f32 / 255.0;
    Rgba { r, g, b, a: 1.0 }.into()
}

/// Adjust a raw `DwmGetColorizationColor` base color to approximate Win11
/// `AccentLight2` (dark mode) or `AccentDark1` (light mode) when `UISettings` is unavailable.
pub fn adjust_colorization_accent(argb: u32, is_dark: bool) -> Hsla {
    let hsla = parse_accent_argb(argb);
    if is_dark {
        Hsla {
            l: hsla.l.clamp(0.68, 0.78),
            s: (hsla.s * 0.85).min(0.85),
            ..hsla
        }
    } else {
        Hsla {
            l: hsla.l.clamp(0.32, 0.44),
            ..hsla
        }
    }
}

/// Read Win11's resolved theme accent shade via `UISettings::GetColorValue`
/// (`AccentLight2` for dark mode, `AccentDark1` for light mode).
#[cfg(windows)]
fn read_ui_accent(is_dark: bool) -> Option<Hsla> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};

    let settings = UISettings::new().ok()?;
    let color_type = if is_dark {
        UIColorType::AccentLight2
    } else {
        UIColorType::AccentDark1
    };
    let c = settings.GetColorValue(color_type).ok()?;
    Some(
        Rgba {
            r: f32::from(c.R) / 255.0,
            g: f32::from(c.G) / 255.0,
            b: f32::from(c.B) / 255.0,
            a: 1.0,
        }
        .into(),
    )
}

#[cfg(not(windows))]
fn read_ui_accent(_is_dark: bool) -> Option<Hsla> {
    None
}

/// Register a `RootPlugin` that clears `gpui-component`'s opaque Root background on frame 0
/// and applies the shared fallback font list, tabular digits, and 1.4 line height.
pub fn install_transparent_root(cx: &mut App) {
    Root::register_plugin(cx, |_, _| TransparentRootSurface);
}

struct TransparentRootSurface;

impl Render for TransparentRootSurface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl RootPlugin for TransparentRootSurface {
    fn prepare(&mut self, window: &mut Window, _: &mut Context<Self>) {
        window.set_rem_size(px(16.0));
    }

    fn style(&self, surface: &mut Stateful<Div>, _: &mut Window, _: &mut App) {
        surface.text_style().font_fallbacks = Some(font_fallbacks());
        surface.text_style().font_features = Some(tabular());
        surface.text_style().line_height = Some(relative(1.4));
        surface
            .style()
            .refine(&StyleRefinement::default().bg(Hsla::transparent_black()));
    }
}

/// Extract the Win32 `HWND` value from a GPUI `Window`.
pub fn window_hwnd(window: &Window) -> Option<isize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return None;
    };
    Some(win32.hwnd.get())
}

/// Returns `true` when the native window is currently minimized (`IsIconic` on Windows).
#[cfg(windows)]
pub fn is_window_minimized(window: &Window) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
    let Some(hwnd_val) = window_hwnd(window) else {
        return false;
    };
    if hwnd_val == 0 {
        return false;
    }
    unsafe { IsIconic(HWND(hwnd_val as *mut _)).as_bool() }
}

#[cfg(not(windows))]
pub fn is_window_minimized(_window: &Window) -> bool {
    false
}

/// Strip `WS_SYSMENU` so Windows does not paint duplicate native caption buttons behind `TitleBar`,
/// while preserving resize/min/max styles and requesting rounded Win11 corners.
#[cfg(windows)]
pub fn disable_native_caption_controls(hwnd_val: isize) -> bool {
    use std::ffi::c_void;
    #[cfg(target_pointer_width = "64")]
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW};
    #[cfg(not(target_pointer_width = "64"))]
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, SetWindowLongW};
    use windows::{
        Win32::Foundation::HWND,
        Win32::Graphics::Dwm::{
            DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            DwmSetWindowAttribute,
        },
        Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetWindowPos, WS_SYSMENU,
        },
    };

    if hwnd_val == 0 {
        return false;
    }

    let hwnd = HWND(hwnd_val as *mut c_void);

    #[cfg(target_pointer_width = "64")]
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    #[cfg(not(target_pointer_width = "64"))]
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) as isize };

    let next = style & !(WS_SYSMENU.0 as isize);
    if next != style {
        #[cfg(target_pointer_width = "64")]
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, next);
        }
        #[cfg(not(target_pointer_width = "64"))]
        unsafe {
            SetWindowLongW(hwnd, GWL_STYLE, next as i32);
        }
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };

    true
}

#[cfg(not(windows))]
pub fn disable_native_caption_controls(_hwnd_val: isize) -> bool {
    false
}

/// Read Windows app theme (`is_dark`) and system DWM accent color (`ARGB`).
#[cfg(windows)]
pub fn read_windows_appearance() -> (bool, Option<u32>) {
    use std::ffi::c_void;
    use windows::{
        Win32::Graphics::Dwm::DwmGetColorizationColor,
        Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        core::w,
    };

    let mut light_value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut light_value as *mut u32).cast::<c_void>()),
            Some(&mut size),
        )
    };
    let is_dark = if status.is_ok() {
        light_value == 0
    } else {
        true
    };

    let mut color: u32 = 0;
    let mut opaque = windows::core::BOOL(0);
    let accent = unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }
        .ok()
        .map(|_| color);

    (is_dark, accent)
}

#[cfg(not(windows))]
pub fn read_windows_appearance() -> (bool, Option<u32>) {
    (true, None)
}

/// Query the true Windows build number via `ntdll.dll!RtlGetVersion` (unaffected by manifest lies).
#[cfg(windows)]
fn current_os_build() -> u32 {
    static OS_BUILD: OnceLock<u32> = OnceLock::new();
    *OS_BUILD.get_or_init(|| {
        use windows::{
            Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Win32::System::SystemInformation::OSVERSIONINFOW,
            core::{s, w},
        };

        type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;

        let Ok(ntdll) = (unsafe { GetModuleHandleW(w!("ntdll.dll")) }) else {
            return 0;
        };
        let Some(proc) = (unsafe { GetProcAddress(ntdll, s!("RtlGetVersion")) }) else {
            return 0;
        };
        let rtl_get_version: RtlGetVersionFn = unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, RtlGetVersionFn>(proc)
        };
        let mut info = OSVERSIONINFOW {
            dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        if unsafe { rtl_get_version(&mut info) } == 0 {
            info.dwBuildNumber
        } else {
            0
        }
    })
}

#[cfg(not(windows))]
fn current_os_build() -> u32 {
    0
}

/// Read the current Windows appearance snapshot (system dark mode, DWM accent ARGB, reduced motion).
pub fn read_os_appearance_snapshot() -> OsAppearanceSnapshot {
    let (system_is_dark, accent_argb) = read_windows_appearance();
    let prefers_reduced_motion = system_prefers_reduced_motion();
    OsAppearanceSnapshot {
        system_is_dark,
        accent_argb,
        prefers_reduced_motion,
    }
}

/// Apply the embedded executable icon resource (ID `1`) via `WM_SETICON` for `ICON_BIG` and `ICON_SMALL`.
#[cfg(windows)]
pub fn apply_window_icons(hwnd_val: isize) -> bool {
    use std::ffi::c_void;
    use windows::{
        Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
        Win32::System::LibraryLoader::GetModuleHandleW,
        Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON,
            SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
        },
        core::PCWSTR,
    };

    // `winresource::WindowsResource::set_icon` embeds the application icon under integer resource ID 1.
    const APP_ICON_RESOURCE_ID: PCWSTR = PCWSTR(std::ptr::without_provenance::<u16>(1));

    if hwnd_val == 0 {
        return false;
    }

    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        return false;
    };
    let hinst = HINSTANCE(module.0);
    let hwnd = HWND(hwnd_val as *mut c_void);

    let big_w = unsafe { GetSystemMetrics(SM_CXICON) };
    let big_h = unsafe { GetSystemMetrics(SM_CYICON) };
    let small_w = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let small_h = unsafe { GetSystemMetrics(SM_CYSMICON) };

    let mut applied = false;

    // `LR_SHARED` returns module-owned handles that Windows manages, so `DestroyIcon` must not be called.
    if let Ok(big) = unsafe {
        LoadImageW(
            Some(hinst),
            APP_ICON_RESOURCE_ID,
            IMAGE_ICON,
            big_w,
            big_h,
            LR_SHARED,
        )
    } && !big.is_invalid()
    {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(big.0 as isize)),
            );
        }
        applied = true;
    }

    if let Ok(small) = unsafe {
        LoadImageW(
            Some(hinst),
            APP_ICON_RESOURCE_ID,
            IMAGE_ICON,
            small_w,
            small_h,
            LR_SHARED,
        )
    } && !small.is_invalid()
    {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(small.0 as isize)),
            );
        }
        applied = true;
    }

    applied
}

#[cfg(not(windows))]
pub fn apply_window_icons(_hwnd_val: isize) -> bool {
    false
}

#[cfg(windows)]
const APPEARANCE_SUBCLASS_ID: usize = 0x5241_494E_u32 as usize;

#[cfg(windows)]
struct AppearanceSubclassState {
    last_packed: AtomicU64,
    tx: async_channel::Sender<()>,
}

#[cfg(windows)]
unsafe extern "system" fn appearance_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_DWMCOLORIZATIONCOLORCHANGED, WM_NCDESTROY, WM_SETTINGCHANGE,
    };

    if umsg == WM_NCDESTROY {
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(appearance_subclass_proc), uid_subclass) };
        if dw_ref_data != 0 {
            drop(unsafe { Box::from_raw(dw_ref_data as *mut AppearanceSubclassState) });
        }
        return unsafe { DefSubclassProc(hwnd, umsg, wparam, lparam) };
    }

    if (umsg == WM_SETTINGCHANGE || umsg == WM_DWMCOLORIZATIONCOLORCHANGED) && dw_ref_data != 0 {
        let state = unsafe { &*(dw_ref_data as *const AppearanceSubclassState) };
        let next_packed = read_os_appearance_snapshot().pack();
        if state.last_packed.swap(next_packed, Ordering::AcqRel) != next_packed {
            let _ = state.tx.try_send(());
        }
    }

    unsafe { DefSubclassProc(hwnd, umsg, wparam, lparam) }
}

/// Install a lightweight Win32 window subclass watching `WM_SETTINGCHANGE` and
/// `WM_DWMCOLORIZATIONCOLORCHANGED`. Signals the returned coalescing channel only when
/// `AppsUseLightTheme`, DWM accent color, or `SPI_GETCLIENTAREAANIMATION` actually changes.
/// Cleans up itself and its heap context exactly once on `WM_NCDESTROY`.
#[cfg(windows)]
pub fn install_appearance_listener(
    hwnd_val: isize,
    initial: OsAppearanceSnapshot,
) -> Option<async_channel::Receiver<()>> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{GetWindowSubclass, SetWindowSubclass};

    if hwnd_val == 0 {
        return None;
    }

    let hwnd = HWND(hwnd_val as *mut c_void);
    if unsafe {
        GetWindowSubclass(
            hwnd,
            Some(appearance_subclass_proc),
            APPEARANCE_SUBCLASS_ID,
            None,
        )
    }
    .as_bool()
    {
        return None;
    }

    let (tx, rx) = async_channel::bounded(1);
    let raw = Box::into_raw(Box::new(AppearanceSubclassState {
        last_packed: AtomicU64::new(initial.pack()),
        tx,
    }));

    let installed = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(appearance_subclass_proc),
            APPEARANCE_SUBCLASS_ID,
            raw as usize,
        )
    };
    if !installed.as_bool() {
        drop(unsafe { Box::from_raw(raw) });
        return None;
    }

    Some(rx)
}

#[cfg(not(windows))]
pub fn install_appearance_listener(
    _hwnd_val: isize,
    _initial: OsAppearanceSnapshot,
) -> Option<async_channel::Receiver<()>> {
    None
}

/// Apply Windows 11 DWM Mica / Mica Alt / Solid backdrop and immersive dark frame.
/// Gates Mica materials on Windows 11 22H2+ (build `>= 22621`) and resets DWM frame margins
/// to zero whenever resolving or falling back to `BackdropMode::Solid`.
#[cfg(windows)]
pub fn apply_windows_backdrop(hwnd_val: isize, mode: BackdropMode, is_dark: bool) -> BackdropMode {
    use std::ffi::c_void;
    use windows::{
        Win32::Foundation::HWND,
        Win32::Graphics::Dwm::{
            DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
            DwmSetWindowAttribute,
        },
        Win32::UI::Controls::MARGINS,
    };

    const ZERO_MARGINS: MARGINS = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: 0,
        cyBottomHeight: 0,
    };

    if hwnd_val == 0 {
        return BackdropMode::Solid;
    }

    disable_native_caption_controls(hwnd_val);

    let hwnd = HWND(hwnd_val as *mut c_void);

    let dark_flag: u32 = u32::from(is_dark);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_flag as *const u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };

    let os_build = current_os_build();
    let target = resolve_requested_backdrop(mode, os_build);
    let margin = backdrop_frame_margin(mode, os_build);

    if target == BackdropMode::Solid {
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &ZERO_MARGINS) };
        if supports_mica_backdrop(os_build) {
            let none: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_NONE;
            let _ = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    (&none as *const DWM_SYSTEMBACKDROP_TYPE).cast::<c_void>(),
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                )
            };
        }
        return BackdropMode::Solid;
    }

    let margins = MARGINS {
        cxLeftWidth: margin,
        cxRightWidth: margin,
        cyTopHeight: margin,
        cyBottomHeight: margin,
    };
    if unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.is_err() {
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &ZERO_MARGINS) };
        return BackdropMode::Solid;
    }

    let backdrop_type: DWM_SYSTEMBACKDROP_TYPE = match target {
        BackdropMode::Mica => DWMSBT_MAINWINDOW,
        BackdropMode::MicaAlt => DWMSBT_TABBEDWINDOW,
        BackdropMode::Solid => DWMSBT_NONE,
    };
    let backdrop_res = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast::<c_void>(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    };
    if backdrop_res.is_err() {
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &ZERO_MARGINS) };
        return BackdropMode::Solid;
    }

    target
}

#[cfg(not(windows))]
pub fn apply_windows_backdrop(
    _hwnd_val: isize,
    _mode: BackdropMode,
    _is_dark: bool,
) -> BackdropMode {
    BackdropMode::Solid
}

/// Returns `true` when Windows disables client-area animations (reduced motion).
#[cfg(windows)]
pub fn system_prefers_reduced_motion() -> bool {
    use std::ffi::c_void;
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut enabled: u32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut u32).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && enabled == 0
}

#[cfg(not(windows))]
pub fn system_prefers_reduced_motion() -> bool {
    false
}

/// Returns `true` when motion should snap immediately (toggle off or OS reduced motion).
pub fn effective_reduce_motion(animations_enabled: bool, os_reduced: bool) -> bool {
    !animations_enabled || os_reduced
}

fn configure_motion_tokens(theme: &mut Theme) {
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

fn scrollbar_thumb_color(is_dark: bool, active: bool) -> Hsla {
    match (is_dark, active) {
        (true, false) => rgbf(255, 255, 255, 0.20),
        (true, true) => rgbf(255, 255, 255, 0.34),
        (false, false) => rgbf(0, 0, 0, 0.22),
        (false, true) => rgbf(0, 0, 0, 0.38),
    }
}

/// Build the Fluent 2 scrollbar theme: 10px transparent track, 4px resting thumb
/// that widens immediately to 6px on hover/drag with a 17px minimum length.
fn build_scrollbar_theme(is_dark: bool) -> ScrollbarTheme {
    let normal = scrollbar_thumb_color(is_dark, false);
    let active = scrollbar_thumb_color(is_dark, true);
    let none = Hsla::transparent_black();
    ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_motion(
            ScrollbarMotion::default()
                .with_enter(Duration::ZERO)
                .with_exit(Duration::ZERO)
                .with_expand(Duration::ZERO),
        )
        .with_styles(
            ScrollbarStyles::default()
                .track(move |t| {
                    t.bg(none)
                        .border_color(none)
                        .width(px(SCROLLBAR_TRACK_WIDTH))
                })
                .track_hover(move |t| {
                    t.bg(none)
                        .border_color(none)
                        .width(px(SCROLLBAR_TRACK_WIDTH))
                })
                .track_active(move |t| {
                    t.bg(none)
                        .border_color(none)
                        .width(px(SCROLLBAR_TRACK_WIDTH))
                })
                .thumb(move |t| {
                    t.bg(normal)
                        .width(px(4.0))
                        .inset(px(3.0))
                        .radius(px(2.0))
                        .min_length(px(SCROLLBAR_MIN_THUMB))
                })
                .thumb_hover(move |t| {
                    t.bg(active)
                        .width(px(6.0))
                        .inset(px(2.0))
                        .radius(px(3.0))
                        .min_length(px(SCROLLBAR_MIN_THUMB))
                })
                .thumb_active(move |t| {
                    t.bg(active)
                        .width(px(6.0))
                        .inset(px(2.0))
                        .radius(px(3.0))
                        .min_length(px(SCROLLBAR_MIN_THUMB))
                }),
        )
}

/// Apply the Fluent 2 scrollbar theme to GPUI Kit's base theme (must run after `Theme::sync_base`).
fn style_library_scrollbars(is_dark: bool, cx: &mut App) {
    gpui_kit::base::Theme::global_mut(cx).scrollbar = build_scrollbar_theme(is_dark);
}

/// Apply Fluent 2 motion policy and reduced-motion flag using a pre-read OS flag,
/// preserving custom scrollbars.
pub fn apply_motion_policy_with(animations_enabled: bool, os_reduced: bool, cx: &mut App) {
    cx.set_reduce_motion(effective_reduce_motion(animations_enabled, os_reduced));
    Theme::update(cx, configure_motion_tokens);
    style_library_scrollbars(shell_palette(cx).is_dark, cx);
}

/// Apply Fluent 2 motion policy and reduced-motion flag, preserving custom scrollbars.
/// Returns whether Windows currently prefers reduced motion.
pub fn apply_motion_policy(animations_enabled: bool, cx: &mut App) -> bool {
    let os_reduced = system_prefers_reduced_motion();
    apply_motion_policy_with(animations_enabled, os_reduced, cx);
    os_reduced
}

fn apply_palette_to_theme(theme: &mut Theme, palette: &ShellPalette) {
    let accent_hover = Hsla {
        l: (palette.accent.l * 1.08).min(1.0),
        ..palette.accent
    };
    let accent_active = palette.accent.opacity(0.9);
    let close_red: Hsla = rgb(0xc42b1c).into();

    theme.font_family = SANS_FONT.into();
    theme.mono_font_family = MONO_FONT.into();
    theme.font_size = px(13.0);
    theme.mono_font_size = px(12.0);
    theme.radius = RADIUS_CONTROL;
    theme.radius_lg = RADIUS_SURFACE;

    theme.colors.foreground = palette.ink;
    theme.colors.muted_foreground = palette.muted;
    theme.colors.background = palette.window_bg;
    theme.colors.primary = palette.accent;
    theme.colors.primary_hover = accent_hover;
    theme.colors.primary_active = accent_active;
    theme.colors.primary_foreground = palette.on_accent;
    theme.colors.accent = palette.hover;
    theme.colors.accent_foreground = palette.ink;
    theme.colors.ring = palette.accent;
    theme.colors.border = palette.stroke;
    theme.colors.input = palette.control_face;
    theme.colors.popover = palette.flyout;
    theme.colors.popover_foreground = palette.ink;
    theme.colors.overlay = palette.scrim;
    theme.colors.muted = palette.layer;

    // Native TitleBar min/max buttons read secondary_* tokens.
    theme.colors.secondary = palette.control_face;
    theme.colors.secondary_hover = palette.hover_strong;
    theme.colors.secondary_active = palette.press;
    theme.colors.secondary_foreground = palette.ink;

    // Native TitleBar close button uses Windows red with white glyph in both modes.
    theme.colors.danger = close_red;
    theme.colors.danger_hover = close_red;
    theme.colors.danger_active = close_red.opacity(0.9);
    theme.colors.danger_foreground = white();

    theme.colors.button = palette.control_face;
    theme.colors.button_hover = palette.control_hover;
    theme.colors.button_active = palette.press;
    theme.colors.button_foreground = palette.ink;
    theme.colors.button_primary = palette.accent;
    theme.colors.button_primary_hover = accent_hover;
    theme.colors.button_primary_active = accent_active;
    theme.colors.button_primary_foreground = palette.on_accent;
    theme.colors.button_secondary = palette.control_face;
    theme.colors.button_secondary_hover = palette.control_hover;
    theme.colors.button_secondary_active = palette.press;
    theme.colors.button_secondary_foreground = palette.ink;
    theme.colors.button_danger = palette.danger;
    theme.colors.button_danger_hover = Hsla {
        l: (palette.danger.l * 1.08).min(1.0),
        ..palette.danger
    };
    theme.colors.button_danger_active = palette.danger.opacity(0.9);
    theme.colors.button_danger_foreground = palette.on_danger;

    theme.colors.title_bar = Hsla::transparent_black();
    theme.colors.title_bar_border = Hsla::transparent_black();
    theme.colors.sidebar = palette.chrome_bg;
    theme.colors.sidebar_border = Hsla::transparent_black();

    theme.colors.tab_bar = palette.control_face;
    theme.colors.tab_bar_segmented = palette.window_bg.blend(palette.control_face);
    theme.colors.tab = Hsla::transparent_black();
    theme.colors.tab_active = palette.control_checked;
    theme.colors.tab_foreground = palette.muted;
    theme.colors.tab_active_foreground = palette.ink;

    theme.colors.switch = palette.faint;
    theme.colors.switch_thumb = palette.window_bg;

    theme.colors.list = Hsla::transparent_black();
    theme.colors.list_hover = palette.hover;
    theme.colors.list_active = palette.selected_bg;
    theme.colors.list_active_border = Hsla::transparent_black();

    theme.colors.success = palette.success;
    theme.colors.warning = palette.warning;
    theme.colors.info = palette.accent;

    configure_motion_tokens(theme);
    theme.tokens = theme.colors.into();
}

/// Apply resolved theme polarity, backdrop, Windows accent, and Fluent 2 tokens to GPUI Kit
/// using a pre-read OS reduced-motion flag.
pub fn apply_fluent_theme_with_reduced(
    is_dark: bool,
    accent_argb: Option<u32>,
    backdrop: BackdropMode,
    animations_enabled: bool,
    os_reduced: bool,
    cx: &mut App,
) -> ShellPalette {
    let target_mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    Theme::change(target_mode, None, cx);

    let accent = read_ui_accent(is_dark)
        .or_else(|| accent_argb.map(|argb| adjust_colorization_accent(argb, is_dark)))
        .unwrap_or_else(|| fallback_accent(is_dark));
    let palette = ShellPalette::resolve(is_dark, backdrop, accent);

    Theme::update(cx, |theme| apply_palette_to_theme(theme, &palette));

    Theme::sync_base(cx);
    style_library_scrollbars(is_dark, cx);
    cx.set_reduce_motion(effective_reduce_motion(animations_enabled, os_reduced));
    cx.set_global(palette);
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_hwnd_backdrop_falls_back_to_solid() {
        assert_eq!(
            apply_windows_backdrop(0, BackdropMode::Mica, true),
            BackdropMode::Solid
        );
        assert_eq!(
            apply_windows_backdrop(0, BackdropMode::MicaAlt, false),
            BackdropMode::Solid
        );
    }

    #[test]
    fn invalid_hwnd_disable_native_caption_controls_returns_false() {
        assert!(!disable_native_caption_controls(0));
    }

    #[test]
    fn invalid_hwnd_win32_helpers_return_safe_defaults() {
        assert!(!apply_window_icons(0));
        let snapshot = OsAppearanceSnapshot {
            system_is_dark: true,
            accent_argb: Some(0xFF00_67C0),
            prefers_reduced_motion: false,
        };
        assert!(install_appearance_listener(0, snapshot).is_none());
    }

    #[test]
    fn mica_build_gating_requires_windows_11_22h2() {
        assert!(!supports_mica_backdrop(19045));
        assert!(!supports_mica_backdrop(22000));
        assert!(supports_mica_backdrop(22621));
        assert!(supports_mica_backdrop(26100));

        assert_eq!(
            resolve_requested_backdrop(BackdropMode::Mica, 22000),
            BackdropMode::Solid
        );
        assert_eq!(
            resolve_requested_backdrop(BackdropMode::MicaAlt, 22000),
            BackdropMode::Solid
        );
        assert_eq!(
            resolve_requested_backdrop(BackdropMode::Mica, 22621),
            BackdropMode::Mica
        );
        assert_eq!(
            resolve_requested_backdrop(BackdropMode::MicaAlt, 26100),
            BackdropMode::MicaAlt
        );
        assert_eq!(
            resolve_requested_backdrop(BackdropMode::Solid, 26100),
            BackdropMode::Solid
        );
    }

    #[test]
    fn backdrop_frame_margin_resets_to_zero_for_solid_or_unsupported_build() {
        assert_eq!(backdrop_frame_margin(BackdropMode::Mica, 22621), -1);
        assert_eq!(backdrop_frame_margin(BackdropMode::MicaAlt, 26100), -1);
        assert_eq!(backdrop_frame_margin(BackdropMode::Mica, 22000), 0);
        assert_eq!(backdrop_frame_margin(BackdropMode::MicaAlt, 19045), 0);
        assert_eq!(backdrop_frame_margin(BackdropMode::Solid, 22621), 0);
        assert_eq!(backdrop_frame_margin(BackdropMode::Solid, 22000), 0);
    }

    #[test]
    fn os_appearance_snapshot_pack_distinguishes_all_fields() {
        let base = OsAppearanceSnapshot {
            system_is_dark: false,
            accent_argb: None,
            prefers_reduced_motion: false,
        };
        let zero_accent = OsAppearanceSnapshot {
            accent_argb: Some(0),
            ..base
        };
        let blue_accent = OsAppearanceSnapshot {
            accent_argb: Some(0xFF00_67C0),
            ..base
        };
        let dark = OsAppearanceSnapshot {
            system_is_dark: true,
            ..blue_accent
        };
        let reduced = OsAppearanceSnapshot {
            prefers_reduced_motion: true,
            ..dark
        };

        assert_ne!(base.pack(), zero_accent.pack());
        assert_ne!(zero_accent.pack(), blue_accent.pack());
        assert_ne!(blue_accent.pack(), dark.pack());
        assert_ne!(dark.pack(), reduced.pack());
        assert_eq!(reduced.pack(), reduced.pack());
    }

    #[test]
    fn os_appearance_sync_diffing_handles_noop_changes_and_overrides() {
        let base = OsAppearanceSnapshot {
            system_is_dark: true,
            accent_argb: Some(0xFF00_67C0),
            prefers_reduced_motion: false,
        };

        // Identical snapshot -> no change.
        let noop = plan_os_appearance_sync(base, base, ThemePreference::System);
        assert!(!noop.any_changed());
        assert!(noop.resolved_is_dark);

        // System theme flip -> updates backdrop and theme.
        let os_light = OsAppearanceSnapshot {
            system_is_dark: false,
            ..base
        };
        let sys_flip = plan_os_appearance_sync(base, os_light, ThemePreference::System);
        assert!(sys_flip.any_changed());
        assert!(!sys_flip.resolved_is_dark);
        assert!(sys_flip.backdrop_changed);
        assert!(sys_flip.theme_changed);
        assert!(!sys_flip.motion_changed);

        // Accent change -> updates theme only.
        let new_accent = OsAppearanceSnapshot {
            accent_argb: Some(0xFF74_4DA9),
            ..base
        };
        let accent_plan = plan_os_appearance_sync(base, new_accent, ThemePreference::System);
        assert!(accent_plan.any_changed());
        assert!(!accent_plan.backdrop_changed);
        assert!(accent_plan.theme_changed);
        assert!(!accent_plan.motion_changed);

        // Reduced-motion flip -> updates motion only.
        let reduced = OsAppearanceSnapshot {
            prefers_reduced_motion: true,
            ..base
        };
        let motion_plan = plan_os_appearance_sync(base, reduced, ThemePreference::System);
        assert!(motion_plan.any_changed());
        assert!(!motion_plan.backdrop_changed);
        assert!(!motion_plan.theme_changed);
        assert!(motion_plan.motion_changed);

        // Explicit Dark override preserved when OS flips to Light alone -> no-op.
        let pinned_dark_noop = plan_os_appearance_sync(base, os_light, ThemePreference::Dark);
        assert!(pinned_dark_noop.resolved_is_dark);
        assert!(!pinned_dark_noop.any_changed());

        // Explicit Dark override preserved when OS flips to Light AND accent + motion change.
        let os_light_accent_motion = OsAppearanceSnapshot {
            system_is_dark: false,
            accent_argb: Some(0xFF74_4DA9),
            prefers_reduced_motion: true,
        };
        let pinned_dark_sync =
            plan_os_appearance_sync(base, os_light_accent_motion, ThemePreference::Dark);
        assert!(pinned_dark_sync.resolved_is_dark);
        assert!(!pinned_dark_sync.backdrop_changed);
        assert!(pinned_dark_sync.theme_changed);
        assert!(pinned_dark_sync.motion_changed);
        assert!(pinned_dark_sync.any_changed());

        // Explicit Light override preserved when OS flips to Dark while motion changes.
        let pinned_light_sync = plan_os_appearance_sync(os_light, reduced, ThemePreference::Light);
        assert!(!pinned_light_sync.resolved_is_dark);
        assert!(!pinned_light_sync.backdrop_changed);
        assert!(!pinned_light_sync.theme_changed);
        assert!(pinned_light_sync.motion_changed);
        assert!(pinned_light_sync.any_changed());
    }

    #[test]
    fn parse_accent_argb_to_hsla() {
        let hsla = parse_accent_argb(0xFF00_67C0);
        let rgb = hsla.to_rgb();
        assert!((rgb.r - 0.0).abs() < 0.01);
        assert!((rgb.g - (0x67 as f32 / 255.0)).abs() < 0.01);
        assert!((rgb.b - (0xc0 as f32 / 255.0)).abs() < 0.01);
        assert!((rgb.a - 1.0).abs() < 0.01);
    }

    #[test]
    fn theme_preference_round_trips_core_theme() {
        for core in [
            rainstaller_core::Theme::System,
            rainstaller_core::Theme::Light,
            rainstaller_core::Theme::Dark,
        ] {
            let pref = ThemePreference::from(core);
            assert_eq!(rainstaller_core::Theme::from(pref), core);
        }
    }

    #[test]
    fn adjust_colorization_accent_brightens_dark_and_darkens_light() {
        let dark = adjust_colorization_accent(0xFF5A_2D82, true);
        assert!((0.68..=0.78).contains(&dark.l), "dark.l={}", dark.l);
        assert!(dark.s <= 0.85, "dark.s={}", dark.s);

        let light = adjust_colorization_accent(0xFFC8_A2E8, false);
        assert!((0.32..=0.44).contains(&light.l), "light.l={}", light.l);
    }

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
    fn scrollbar_theme_uses_fluent_dimensions_and_instant_motion() {
        for is_dark in [true, false] {
            let sb = build_scrollbar_theme(is_dark);
            assert_eq!(sb.mode(), ScrollbarMode::Always);
            assert_eq!(sb.motion().enter(), Duration::ZERO);
            assert_eq!(sb.motion().exit(), Duration::ZERO);
            assert_eq!(sb.motion().expand(), Duration::ZERO);
        }
        assert!((scrollbar_thumb_color(false, false).a - 0.22).abs() < 1e-3);
        assert!((scrollbar_thumb_color(false, true).a - 0.38).abs() < 1e-3);
        assert!((scrollbar_thumb_color(true, false).a - 0.20).abs() < 1e-3);
        assert!((scrollbar_thumb_color(true, true).a - 0.34).abs() < 1e-3);
    }

    #[test]
    fn font_fallback_list_covers_cjk_and_regional_scripts() {
        assert!(INTERFACE_FONT_FALLBACKS.contains(&"Meiryo"));
        assert!(INTERFACE_FONT_FALLBACKS.contains(&"Malgun Gothic"));
        assert!(INTERFACE_FONT_FALLBACKS.contains(&"Microsoft JhengHei UI"));
        assert!(INTERFACE_FONT_FALLBACKS.contains(&"Nirmala UI"));
        assert!(INTERFACE_FONT_FALLBACKS.contains(&"Segoe UI Historic"));
        let unique: std::collections::HashSet<&str> =
            INTERFACE_FONT_FALLBACKS.iter().copied().collect();
        assert_eq!(unique.len(), INTERFACE_FONT_FALLBACKS.len());
    }

    #[test]
    fn mix_interpolates_premultiplied_srgb_and_alpha() {
        let clear = Hsla::transparent_black();
        let accent: Hsla = rgb(0x4cc2ff).into();
        let mid = mix(clear, accent, 0.5);
        assert!((mid.a - 0.5).abs() < 0.01);
        let mid_rgb = mid.to_rgb();
        let acc_rgb = accent.to_rgb();
        assert!((mid_rgb.r - acc_rgb.r).abs() < 0.01);
        assert!((mid_rgb.g - acc_rgb.g).abs() < 0.01);
        assert!((mid_rgb.b - acc_rgb.b).abs() < 0.01);
        assert_eq!(mix(clear, accent, 0.0).a, 0.0);
        assert!((mix(clear, accent, 1.0).a - 1.0).abs() < 0.001);
    }

    #[test]
    fn remainder_matches_stroke_strong_when_layered_over_stroke() {
        let stroke = rgbf(255, 255, 255, 0.07);
        let strong = rgbf(255, 255, 255, 0.12);
        let edge = remainder(stroke, strong);
        let combined = 1.0 - (1.0 - stroke.a) * (1.0 - edge.a);
        assert!((combined - strong.a).abs() < 1e-4);
    }

    #[test]
    fn shell_palette_invariants_hold_across_all_six_modes() {
        let accent: Hsla = rgb(0x4cc2ff).into();
        for is_dark in [true, false] {
            for backdrop in [
                BackdropMode::Mica,
                BackdropMode::MicaAlt,
                BackdropMode::Solid,
            ] {
                let p = ShellPalette::resolve(is_dark, backdrop, accent);
                assert_eq!(p.is_dark, is_dark);
                if matches!(backdrop, BackdropMode::Solid) {
                    assert_eq!(p.chrome_bg.a, 1.0);
                } else {
                    assert_eq!(p.chrome_bg.a, 0.0);
                }
                assert!(p.layer.a > 0.0 && p.layer.a < 1.0);
                assert!(p.layer_strong.a > 0.0 && p.layer_strong.a < 1.0);
                assert!(p.control_face.a > 0.0 && p.control_face.a < 1.0);
                assert!(p.control_hover.a > 0.0 && p.control_hover.a < 1.0);
                assert_eq!(p.flyout.a, 1.0);
                assert!((p.selected_bg.a - SELECTED_TINT).abs() < 1e-4);
            }
        }
        assert_eq!(RADIUS_CONTROL, px(4.0));
        assert_eq!(RADIUS_SEGMENT_PILL, px(5.0));
        assert_eq!(RADIUS_CARD, px(6.0));
        assert_eq!(RADIUS_SURFACE, px(8.0));
        assert_eq!(RADIUS_PILL, px(13.0));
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
    fn theme_tokens_use_control_radius_and_hover_accent_fill() {
        for is_dark in [true, false] {
            let palette =
                ShellPalette::resolve(is_dark, BackdropMode::Mica, fallback_accent(is_dark));
            let mut theme = Theme::default();
            apply_palette_to_theme(&mut theme, &palette);

            assert_eq!(theme.radius, RADIUS_CONTROL);
            assert_eq!(theme.radius_lg, RADIUS_SURFACE);
            assert_eq!(theme.colors.accent, palette.hover);
            assert_eq!(theme.tokens.accent.color, palette.hover);
            assert_eq!(theme.colors.accent_foreground, palette.ink);

            let hovered = theme.colors.popover.blend(theme.colors.accent);
            if is_dark {
                assert!(
                    hovered.l > theme.colors.popover.l,
                    "dark hover should lift brighter than popover: {hovered:?} vs {:?}",
                    theme.colors.popover
                );
            } else {
                assert!(
                    hovered.l < theme.colors.popover.l,
                    "light hover should tint darker than popover: {hovered:?} vs {:?}",
                    theme.colors.popover
                );
            }
        }
    }
}
