use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::{
    App, Context, Div, FontFallbacks, FontFeatures, FontWeight, Global, Hsla, IntoElement, Pixels,
    Refineable as _, Render, Rgba, Stateful, StyleRefinement, Styled as _, Window,
    WindowBackgroundAppearance,
    base::{Root, RootPlugin, ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme},
    component::{Theme, ThemeMode},
    div, px, relative, rgb, white,
};

use crate::{motion, platform_win};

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
pub(crate) fn style_library_scrollbars(is_dark: bool, cx: &mut App) {
    gpui_kit::base::Theme::global_mut(cx).scrollbar = build_scrollbar_theme(is_dark);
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

    motion::configure_motion_tokens(theme);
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

    let accent = platform_win::read_ui_accent(is_dark)
        .or_else(|| accent_argb.map(|argb| platform_win::adjust_colorization_accent(argb, is_dark)))
        .unwrap_or_else(|| fallback_accent(is_dark));
    let palette = ShellPalette::resolve(is_dark, backdrop, accent);

    Theme::update(cx, |theme| apply_palette_to_theme(theme, &palette));

    Theme::sync_base(cx);
    style_library_scrollbars(is_dark, cx);
    cx.set_reduce_motion(motion::effective_reduce_motion(
        animations_enabled,
        os_reduced,
    ));
    cx.set_global(palette);
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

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
