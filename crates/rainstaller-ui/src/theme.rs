use std::time::Duration;

use gpui_kit::{
    App, Context, Div, Global, Hsla, IntoElement, Pixels, Refineable as _, Render, Rgba, Stateful,
    StyleRefinement, Styled as _, Window, WindowBackgroundAppearance,
    base::{Easing, Root, RootPlugin, Spring, Transition},
    component::{ActiveTheme as _, Theme, ThemeMode},
    div, px, rems, rgba,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Shared Fluent corner radii for grouped cards, inline banners, and nav/icon pills.
pub const RADIUS_CARD: Pixels = px(12.0);
pub const RADIUS_BANNER: Pixels = px(10.0);
pub const RADIUS_PILL: Pixels = px(8.0);
pub const RADIUS_SEGMENT_TRACK: Pixels = px(6.0);
pub const RADIUS_SEGMENT_ITEM: Pixels = px(4.0);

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

/// Win11 Fluent 2-tier Mica palette tokens for chrome, content sheet, grouped cards,
/// tonal controls, and calm semantic badges/banners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellPalette {
    pub is_dark: bool,
    /// Tier 0: darker/richer translucent wash over Mica for TitleBar and Sidebar.
    pub chrome_bg: Hsla,
    /// Tier 1: elevated brighter content canvas.
    pub sheet_bg: Hsla,
    pub sheet_border: Hsla,
    /// Tier 2: softly elevated grouped rounded cards.
    pub surface_card: Hsla,
    pub card_border: Hsla,
    /// Quiet inner hairline divider inside grouped cards.
    pub divider: Hsla,
    /// Recessed icon tiles, folder chip, metadata wells.
    pub surface_subtle: Hsla,
    pub row_hover_bg: Hsla,
    pub row_selected_bg: Hsla,
    pub row_selected_border: Hsla,
    pub active_nav_bg: Hsla,
    pub active_nav_border: Hsla,
    pub accent_soft_bg: Hsla,
    /// Calm tonal secondary control surface.
    pub tonal_bg: Hsla,
    pub tonal_hover_bg: Hsla,
    /// Translucent Mica-friendly segmented switcher tokens.
    pub segmented_track_bg: Hsla,
    pub segmented_track_border: Hsla,
    pub segmented_active_bg: Hsla,
    pub segmented_active_border: Hsla,
    pub segmented_hover_bg: Hsla,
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
        if is_dark {
            Self {
                is_dark: true,
                chrome_bg: if is_mica {
                    Hsla::transparent_black()
                } else {
                    rgba(0x2020_20ff).into()
                },
                sheet_bg: if is_mica {
                    rgba(0xffff_ff09).into()
                } else {
                    rgba(0x2727_2aff).into()
                },
                sheet_border: rgba(0xffff_ff12).into(),
                surface_card: if is_mica {
                    rgba(0xffff_ff0f).into()
                } else {
                    rgba(0x2e2e_32ff).into()
                },
                card_border: rgba(0xffff_ff12).into(),
                divider: rgba(0xffff_ff0d).into(),
                surface_subtle: rgba(0xffff_ff0f).into(),
                row_hover_bg: rgba(0xffff_ff0c).into(),
                row_selected_bg: rgba(0xffff_ff14).into(),
                row_selected_border: rgba(0xffff_ff1f).into(),
                active_nav_bg: rgba(0xffff_ff0f).into(),
                active_nav_border: rgba(0xffff_ff12).into(),
                accent_soft_bg: Hsla { a: 0.14, ..accent },
                tonal_bg: rgba(0xffff_ff0f).into(),
                tonal_hover_bg: rgba(0xffff_ff16).into(),
                segmented_track_bg: rgba(0x0000_0026).into(),
                segmented_track_border: rgba(0xffff_ff14).into(),
                segmented_active_bg: rgba(0xffff_ff20).into(),
                segmented_active_border: rgba(0xffff_ff24).into(),
                segmented_hover_bg: rgba(0xffff_ff0e).into(),
                badge_neutral_bg: rgba(0xffff_ff12).into(),
                badge_neutral_fg: rgba(0xd0d4_dcff).into(),
                badge_success_bg: rgba(0x6cc0_7020).into(),
                badge_success_fg: rgba(0x6cc0_70ff).into(),
                badge_warning_bg: rgba(0xe5b5_671c).into(),
                badge_warning_fg: rgba(0xe5b5_67ff).into(),
                badge_danger_bg: rgba(0xe883_881e).into(),
                badge_danger_fg: rgba(0xe883_88ff).into(),
                banner_warning_bg: rgba(0xe5b5_6712).into(),
                banner_warning_border: rgba(0xe5b5_672c).into(),
                banner_warning_fg: rgba(0xe2c0_86ff).into(),
                banner_danger_bg: rgba(0xe883_8814).into(),
                banner_danger_border: rgba(0xe883_8830).into(),
                banner_danger_fg: rgba(0xeba1_a5ff).into(),
            }
        } else {
            Self {
                is_dark: false,
                chrome_bg: if is_mica {
                    Hsla::transparent_black()
                } else {
                    rgba(0xf3f3_f3ff).into()
                },
                sheet_bg: if is_mica {
                    rgba(0xffff_ff80).into()
                } else {
                    rgba(0xf8f8_faff).into()
                },
                sheet_border: rgba(0x0000_0013).into(),
                surface_card: if is_mica {
                    rgba(0xffff_ffc7).into()
                } else {
                    rgba(0xffff_ffff).into()
                },
                card_border: rgba(0x0000_0013).into(),
                divider: rgba(0x0000_000d).into(),
                surface_subtle: rgba(0x0000_0008).into(),
                row_hover_bg: rgba(0x0000_000a).into(),
                row_selected_bg: rgba(0x0000_000f).into(),
                row_selected_border: rgba(0x0000_0024).into(),
                active_nav_bg: rgba(0x0000_000f).into(),
                active_nav_border: rgba(0x0000_0013).into(),
                accent_soft_bg: Hsla { a: 0.11, ..accent },
                tonal_bg: rgba(0xffff_ffb8).into(),
                tonal_hover_bg: rgba(0xfafa_fa8c).into(),
                segmented_track_bg: rgba(0x0000_000d).into(),
                segmented_track_border: rgba(0x0000_0014).into(),
                segmented_active_bg: if is_mica {
                    rgba(0xffff_ffe6).into()
                } else {
                    rgba(0xffff_ffff).into()
                },
                segmented_active_border: rgba(0x0000_0018).into(),
                segmented_hover_bg: rgba(0x0000_000a).into(),
                badge_neutral_bg: rgba(0x0000_000d).into(),
                badge_neutral_fg: rgba(0x3f44_4eff).into(),
                badge_success_bg: rgba(0x1679_4c16).into(),
                badge_success_fg: rgba(0x1679_4cff).into(),
                badge_warning_bg: rgba(0x8a53_0016).into(),
                badge_warning_fg: rgba(0x8a53_00ff).into(),
                badge_danger_bg: rgba(0xb92b_2716).into(),
                badge_danger_fg: rgba(0xb92b_27ff).into(),
                banner_warning_bg: rgba(0xb469_0e0e).into(),
                banner_warning_border: rgba(0xb469_0e28).into(),
                banner_warning_fg: rgba(0x7c4a_03ff).into(),
                banner_danger_bg: rgba(0xb92b_270f).into(),
                banner_danger_border: rgba(0xb92b_2728).into(),
                banner_danger_fg: rgba(0x9a21_1eff).into(),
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
        let accent = fallback_accent(is_dark);
        ShellPalette::resolve(is_dark, BackdropMode::Solid, accent)
    })
}

fn fallback_accent(is_dark: bool) -> Hsla {
    if is_dark {
        rgba(0x4cc2_ffff).into()
    } else {
        rgba(0x0067_c0ff).into()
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
/// (`AccentLight2` for dark mode, `AccentDark1` for light mode), matching Argus.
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
/// so DWM Mica shows through without touching `theme.tokens.background` for Dialog/TabBar/Kbd.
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

/// Apply Windows 11 DWM Mica / Mica Alt / Solid backdrop and immersive dark frame.
/// Falls back cleanly to `BackdropMode::Solid` on invalid HWND, Windows 10, or DWM error.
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

    let margins = match mode {
        BackdropMode::Mica | BackdropMode::MicaAlt => MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        },
        BackdropMode::Solid => MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        },
    };
    if unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.is_err() {
        return BackdropMode::Solid;
    }

    let backdrop_type: DWM_SYSTEMBACKDROP_TYPE = match mode {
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
        return BackdropMode::Solid;
    }

    mode
}

#[cfg(not(windows))]
pub fn apply_windows_backdrop(
    _hwnd_val: isize,
    _mode: BackdropMode,
    _is_dark: bool,
) -> BackdropMode {
    BackdropMode::Solid
}

/// Native Win11 motion timing: crisp 120–160ms ease-out with zero bounce/overshoot.
pub const MOTION_FAST_MS: u64 = 120;
pub const MOTION_NORMAL_MS: u64 = 150;
pub const MOTION_SLOW_MS: u64 = 160;
pub const MOTION_SPRING_MS: u64 = 140;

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
pub fn effective_reduce_motion(animations_enabled: bool) -> bool {
    !animations_enabled || system_prefers_reduced_motion()
}

fn configure_motion_tokens(theme: &mut Theme) {
    let ease_out =
        Easing::cubic_bezier(0.16, 1.0, 0.3, 1.0).expect("static ease-out curve is valid");
    let ease_exit =
        Easing::cubic_bezier(0.25, 0.0, 0.25, 1.0).expect("static ease-exit curve is valid");
    theme.motion.duration_fast = Duration::from_millis(MOTION_FAST_MS);
    theme.motion.duration_normal = Duration::from_millis(MOTION_NORMAL_MS);
    theme.motion.duration_slow = Duration::from_millis(MOTION_SLOW_MS);
    theme.motion.easing_enter = ease_out.clone();
    theme.motion.easing_exit = ease_exit;
    theme.motion.easing_move = ease_out;
    // Critically damped (1.0) = zero bounce / overshoot on Switch thumb and controls.
    theme.motion.spring_control =
        Spring::new(Duration::from_millis(MOTION_SPRING_MS)).with_damping(1.0);
    theme.motion.spring_move = Spring::new(Duration::from_millis(MOTION_SPRING_MS))
        .with_damping(1.0)
        .with_epsilon(0.1);
    theme.motion.distance_short = rems(0.25);
}

/// Apply the app's native 120–160ms ease-out motion policy and reduced-motion flag.
pub fn apply_motion_policy(animations_enabled: bool, cx: &mut App) {
    cx.set_reduce_motion(effective_reduce_motion(animations_enabled));
    Theme::update(cx, configure_motion_tokens);
}

/// Crisp 120ms ease-out transition for pills, row hover/selection, and fades.
pub fn fast_transition(cx: &App) -> Transition {
    let motion = cx.theme().motion_tokens();
    Transition::new(motion.duration_fast).easing(motion.easing_move.clone())
}

/// Crisp 150ms ease-out transition for inspector and dialog open/close.
pub fn normal_transition(cx: &App) -> Transition {
    let motion = cx.theme().motion_tokens();
    Transition::new(motion.duration_normal).easing(motion.easing_enter.clone())
}

/// Apply resolved theme preference, backdrop, Windows accent, and Win11 Fluent tokens to GPUI Kit.
pub fn apply_fluent_theme(
    pref: ThemePreference,
    backdrop: BackdropMode,
    animations_enabled: bool,
    cx: &mut App,
) -> ShellPalette {
    let (system_is_dark, accent_argb) = read_windows_appearance();
    let is_dark = pref.resolve_dark(system_is_dark);
    let target_mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    Theme::change(target_mode, None, cx);

    let accent = read_ui_accent(is_dark)
        .or_else(|| accent_argb.map(|argb| adjust_colorization_accent(argb, is_dark)))
        .unwrap_or_else(|| fallback_accent(is_dark));
    let accent_hover = Hsla {
        l: (accent.l + if is_dark { 0.05 } else { -0.04 }).clamp(0.0, 1.0),
        ..accent
    };
    let accent_active = Hsla {
        l: (accent.l + if is_dark { -0.06 } else { -0.08 }).clamp(0.0, 1.0),
        ..accent
    };
    let primary_fg: Hsla = if accent.l > 0.56 {
        rgba(0x0b0d_10ff).into()
    } else {
        rgba(0xffff_ffff).into()
    };
    let palette = ShellPalette::resolve(is_dark, backdrop, accent);
    let window_bg: Hsla = if is_dark {
        rgba(0x2020_20ff).into()
    } else {
        rgba(0xf3f3_f3ff).into()
    };

    let tonal_active: Hsla = if is_dark {
        rgba(0xffff_ff22).into()
    } else {
        rgba(0x0000_0018).into()
    };
    let fg: Hsla = if is_dark {
        rgba(0xf1f2_f6ff).into()
    } else {
        rgba(0x1b1c_22ff).into()
    };
    let muted_fg: Hsla = if is_dark {
        rgba(0xa9ad_bbff).into()
    } else {
        rgba(0x5b5f_6dff).into()
    };
    let danger_fg: Hsla = if is_dark {
        rgba(0x1e08_0aff).into()
    } else {
        rgba(0xffff_ffff).into()
    };

    Theme::update(cx, |theme| {
        theme.font_family = "Segoe UI Variable".into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(14.0);
        theme.mono_font_size = px(13.0);
        theme.radius = px(6.0);
        theme.radius_lg = RADIUS_CARD;

        theme.colors.foreground = fg;
        theme.colors.muted_foreground = muted_fg;
        theme.colors.primary = accent;
        theme.colors.primary_hover = accent_hover;
        theme.colors.primary_active = accent_active;
        theme.colors.primary_foreground = primary_fg;
        theme.colors.ring = accent;

        // Wire explicit button_* tokens so gpui-component stops falling back to harsh white.
        theme.colors.button = palette.tonal_bg;
        theme.colors.button_hover = palette.tonal_hover_bg;
        theme.colors.button_active = tonal_active;
        theme.colors.button_foreground = fg;
        theme.colors.button_primary = accent;
        theme.colors.button_primary_hover = accent_hover;
        theme.colors.button_primary_active = accent_active;
        theme.colors.button_primary_foreground = primary_fg;
        theme.colors.button_secondary = palette.tonal_bg;
        theme.colors.button_secondary_hover = palette.tonal_hover_bg;
        theme.colors.button_secondary_active = tonal_active;
        theme.colors.button_secondary_foreground = fg;
        theme.colors.button_danger = palette.badge_danger_fg;
        theme.colors.button_danger_hover = Hsla {
            l: (palette.badge_danger_fg.l + if is_dark { 0.05 } else { -0.05 }).clamp(0.0, 1.0),
            ..palette.badge_danger_fg
        };
        theme.colors.button_danger_active = Hsla {
            l: (palette.badge_danger_fg.l - 0.06).clamp(0.0, 1.0),
            ..palette.badge_danger_fg
        };
        theme.colors.button_danger_foreground = danger_fg;

        theme.colors.title_bar = Hsla::transparent_black();
        theme.colors.title_bar_border = Hsla::transparent_black();
        theme.colors.background = window_bg;
        theme.colors.sidebar = palette.chrome_bg;
        theme.colors.sidebar_border = Hsla::transparent_black();
        theme.colors.border = palette.card_border;
        theme.colors.input = if is_dark {
            rgba(0xffff_ff1a).into()
        } else {
            rgba(0x0000_0018).into()
        };
        theme.colors.popover = if is_dark {
            rgba(0x2829_30ff).into()
        } else {
            rgba(0xfafa_fcff).into()
        };
        theme.colors.muted = palette.surface_subtle;
        theme.colors.secondary = palette.tonal_bg;
        theme.colors.secondary_hover = palette.tonal_hover_bg;
        theme.colors.secondary_active = tonal_active;
        theme.colors.secondary_foreground = fg;

        theme.colors.tab_bar = palette.surface_subtle;
        theme.colors.tab_bar_segmented = palette.segmented_track_bg;
        theme.colors.tab = Hsla::transparent_black();
        theme.colors.tab_active = palette.segmented_active_bg;
        theme.colors.tab_foreground = muted_fg;
        theme.colors.tab_active_foreground = fg;

        theme.colors.switch = if is_dark {
            rgba(0x6f73_84ff).into()
        } else {
            rgba(0x8e92_a0ff).into()
        };
        theme.colors.switch_thumb = if is_dark {
            rgba(0x2020_20ff).into()
        } else {
            rgba(0xffff_ffff).into()
        };

        theme.colors.list = Hsla::transparent_black();
        theme.colors.list_hover = palette.row_hover_bg;
        theme.colors.list_active = palette.row_selected_bg;
        theme.colors.list_active_border = palette.row_selected_border;
        theme.colors.success = palette.badge_success_fg;
        theme.colors.warning = palette.badge_warning_fg;
        theme.colors.danger = palette.badge_danger_fg;
        theme.colors.danger_foreground = danger_fg;
        theme.colors.info = accent;
        configure_motion_tokens(theme);
        theme.tokens = theme.colors.into();
    });

    Theme::sync_base(cx);
    cx.set_reduce_motion(effective_reduce_motion(animations_enabled));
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
    fn shell_palette_resolve_provides_two_tier_separation_and_card_tier() {
        let accent: Hsla = rgba(0x4cc2_ffff).into();
        let dark_mica = ShellPalette::resolve(true, BackdropMode::Mica, accent);
        let dark_solid = ShellPalette::resolve(true, BackdropMode::Solid, accent);
        let light_mica = ShellPalette::resolve(false, BackdropMode::MicaAlt, accent);
        let light_solid = ShellPalette::resolve(false, BackdropMode::Solid, accent);

        assert!(dark_mica.is_dark);
        assert_ne!(dark_mica.chrome_bg, dark_mica.sheet_bg);
        assert_ne!(dark_mica.sheet_bg, dark_mica.surface_card);
        assert!(dark_mica.chrome_bg.a < dark_mica.sheet_bg.a);
        assert!(dark_mica.sheet_bg.a < 1.0);
        assert_eq!(dark_mica.active_nav_bg.s, 0.0);
        assert!((dark_mica.active_nav_bg.a - 0.06).abs() < 0.01);
        assert_eq!(dark_solid.chrome_bg.a, 1.0);
        assert_eq!(dark_solid.sheet_bg.a, 1.0);
        assert_ne!(dark_solid.chrome_bg, dark_solid.sheet_bg);
        assert_ne!(dark_solid.sheet_bg, dark_solid.surface_card);

        assert!(!light_mica.is_dark);
        assert_ne!(light_mica.chrome_bg, light_mica.sheet_bg);
        assert_ne!(light_mica.sheet_bg, light_mica.surface_card);
        assert!(light_mica.chrome_bg.a < light_mica.sheet_bg.a);
        assert!(light_mica.sheet_bg.a < 1.0);
        assert_eq!(light_solid.chrome_bg.a, 1.0);
        assert_eq!(light_solid.sheet_bg.a, 1.0);
        assert_ne!(light_solid.chrome_bg, light_solid.sheet_bg);
        assert_ne!(light_solid.sheet_bg, light_solid.surface_card);

        assert_ne!(dark_solid.badge_success_fg, light_solid.badge_success_fg);
        assert_ne!(dark_solid.badge_warning_fg, light_solid.badge_warning_fg);
        assert_ne!(dark_solid.badge_danger_fg, light_solid.badge_danger_fg);
    }

    #[test]
    fn segmented_tokens_are_translucent_and_elevated_across_all_modes() {
        let accent: Hsla = rgba(0x4cc2_ffff).into();
        for is_dark in [true, false] {
            for backdrop in [
                BackdropMode::Mica,
                BackdropMode::MicaAlt,
                BackdropMode::Solid,
            ] {
                let p = ShellPalette::resolve(is_dark, backdrop, accent);
                assert!(p.segmented_track_bg.a > 0.0 && p.segmented_track_bg.a < 1.0);
                assert!(p.segmented_track_border.a > 0.0 && p.segmented_track_border.a < 1.0);
                assert!(p.segmented_active_bg.a > 0.0);
                if !matches!(backdrop, BackdropMode::Solid) {
                    assert!(p.segmented_active_bg.a < 1.0);
                }
                if is_dark {
                    assert!(p.segmented_active_bg.l > p.segmented_track_bg.l);
                }
                assert!(p.segmented_active_border.a > 0.0);
                assert!(
                    p.segmented_hover_bg.a > 0.0
                        && p.segmented_hover_bg.a < p.segmented_active_bg.a
                );
            }
        }
        assert_eq!(RADIUS_SEGMENT_TRACK, px(6.0));
        assert_eq!(RADIUS_SEGMENT_ITEM, px(4.0));
    }

    #[test]
    fn effective_reduce_motion_honors_toggle_and_bounds() {
        assert!(effective_reduce_motion(false));
        assert!((120..=160).contains(&MOTION_FAST_MS));
        assert!((120..=160).contains(&MOTION_NORMAL_MS));
        assert!((120..=160).contains(&MOTION_SLOW_MS));
        assert!((120..=160).contains(&MOTION_SPRING_MS));
    }
}
