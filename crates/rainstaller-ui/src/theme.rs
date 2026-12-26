use gpui_kit::{
    App, Global, Hsla, Rgba, Window, WindowBackgroundAppearance,
    component::{Theme, ThemeMode},
    px, rgba,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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

    pub fn next(self) -> Self {
        match self {
            Self::Mica => Self::MicaAlt,
            Self::MicaAlt => Self::Solid,
            Self::Solid => Self::Mica,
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

    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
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

/// Win11 Fluent palette tokens for the Mica shell, elevated sheet, cards, rows, and badges.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // Fields consumed across Tasks 10-11.
pub struct ShellPalette {
    pub is_dark: bool,
    pub chrome_bg: Hsla,
    pub sheet_bg: Hsla,
    pub sheet_border: Hsla,
    pub surface_subtle: Hsla,
    pub surface_card: Hsla,
    pub row_hover_bg: Hsla,
    pub row_selected_bg: Hsla,
    pub row_selected_border: Hsla,
    pub active_nav_bg: Hsla,
    pub accent_soft_bg: Hsla,
    pub badge_neutral_bg: Hsla,
    pub badge_neutral_fg: Hsla,
    pub badge_success_bg: Hsla,
    pub badge_success_fg: Hsla,
    pub badge_warning_bg: Hsla,
    pub badge_warning_fg: Hsla,
    pub badge_danger_bg: Hsla,
    pub badge_danger_fg: Hsla,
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
                    rgba(0x2424_24dc).into()
                } else {
                    rgba(0x2727_27ff).into()
                },
                sheet_border: rgba(0xffff_ff14).into(),
                surface_subtle: rgba(0xffff_ff0a).into(),
                surface_card: if is_mica {
                    rgba(0x2c2c_2ce0).into()
                } else {
                    rgba(0x2e2e_2eff).into()
                },
                row_hover_bg: rgba(0xffff_ff0d).into(),
                row_selected_bg: rgba(0xffff_ff14).into(),
                row_selected_border: rgba(0xffff_ff24).into(),
                active_nav_bg: rgba(0xffff_ff12).into(),
                accent_soft_bg: Hsla { a: 0.16, ..accent },
                badge_neutral_bg: rgba(0xffff_ff14).into(),
                badge_neutral_fg: rgba(0xe0e0_e0ff).into(),
                badge_success_bg: rgba(0x6ccb_5f24).into(),
                badge_success_fg: rgba(0x6ccb_5fff).into(),
                badge_warning_bg: rgba(0xfce1_0024).into(),
                badge_warning_fg: rgba(0xfce1_00ff).into(),
                badge_danger_bg: rgba(0xff99_a424).into(),
                badge_danger_fg: rgba(0xff99_a4ff).into(),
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
                    rgba(0xffff_ffe0).into()
                } else {
                    rgba(0xfbfb_fbff).into()
                },
                sheet_border: rgba(0x0000_0014).into(),
                surface_subtle: rgba(0x0000_000a).into(),
                surface_card: if is_mica {
                    rgba(0xffff_ffee).into()
                } else {
                    rgba(0xffff_ffff).into()
                },
                row_hover_bg: rgba(0x0000_0008).into(),
                row_selected_bg: rgba(0x0000_000f).into(),
                row_selected_border: rgba(0x0000_001e).into(),
                active_nav_bg: rgba(0x0000_000c).into(),
                accent_soft_bg: Hsla { a: 0.12, ..accent },
                badge_neutral_bg: rgba(0x0000_000f).into(),
                badge_neutral_fg: rgba(0x3a3a_3aff).into(),
                badge_success_bg: rgba(0x0f7b_0f1a).into(),
                badge_success_fg: rgba(0x0f7b_0fff).into(),
                badge_warning_bg: rgba(0x9d5d_001a).into(),
                badge_warning_fg: rgba(0x9d5d_00ff).into(),
                badge_danger_bg: rgba(0xc42b_1c1a).into(),
                badge_danger_fg: rgba(0xc42b_1cff).into(),
            }
        }
    }
}

/// Read the active `ShellPalette` global, falling back to a solid Fluent palette if unset.
#[allow(dead_code)] // Consumed across Tasks 10-11.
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
        rgba(0x60cd_ffff).into()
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
    #[cfg(target_pointer_width = "64")]
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW};
    #[cfg(not(target_pointer_width = "64"))]
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, SetWindowLongW};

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
    let res = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop_type as *const DWM_SYSTEMBACKDROP_TYPE).cast::<c_void>(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
    };
    if res.is_err() {
        return BackdropMode::Solid;
    }

    mode
}

#[cfg(not(windows))]
pub fn apply_windows_backdrop(_hwnd_val: isize, _mode: BackdropMode, _is_dark: bool) -> BackdropMode {
    BackdropMode::Solid
}

/// Apply resolved theme preference, backdrop, Windows accent, and Win11 Fluent tokens to GPUI Kit.
pub fn apply_fluent_theme(
    pref: ThemePreference,
    backdrop: BackdropMode,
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

    let accent = accent_argb
        .map(parse_accent_argb)
        .unwrap_or_else(|| fallback_accent(is_dark));
    let palette = ShellPalette::resolve(is_dark, backdrop, accent);

    Theme::update(cx, |theme| {
        theme.font_family = "Segoe UI Variable".into();
        theme.mono_font_family = "Cascadia Mono".into();
        theme.font_size = px(13.0);
        theme.mono_font_size = px(11.5);
        theme.radius = px(6.0);
        theme.radius_lg = px(8.0);
        theme.colors.primary = accent;
        theme.colors.ring = accent;
        theme.colors.primary_foreground = if is_dark {
            rgba(0x0a0a_0aff).into()
        } else {
            rgba(0xffff_ffff).into()
        };
        theme.colors.title_bar = palette.chrome_bg;
        theme.colors.title_bar_border = Hsla::transparent_black();
        theme.colors.background = palette.chrome_bg;
        theme.colors.sidebar = palette.chrome_bg;
        theme.colors.sidebar_border = Hsla::transparent_black();
        theme.colors.border = palette.sheet_border;
        theme.colors.input = if is_dark {
            rgba(0xffff_ff1f).into()
        } else {
            rgba(0x0000_001f).into()
        };
        theme.colors.popover = if is_dark {
            rgba(0x2c2c_2cff).into()
        } else {
            rgba(0xf9f9_f9ff).into()
        };
        theme.colors.muted = palette.surface_subtle;
        theme.colors.secondary = palette.surface_subtle;
        theme.colors.list = Hsla::transparent_black();
        theme.colors.list_hover = palette.row_hover_bg;
        theme.colors.list_active = palette.row_selected_bg;
        theme.colors.list_active_border = palette.row_selected_border;
        theme.colors.success = palette.badge_success_fg;
        theme.colors.warning = palette.badge_warning_fg;
        theme.colors.danger = palette.badge_danger_fg;
        theme.colors.info = accent;
    });

    cx.set_global(palette);
    palette
}

/// Thin compatibility wrapper kept for `spike_view` until Task 10 replaces it.
pub fn apply_spike_theme(
    pref: ThemePreference,
    backdrop: BackdropMode,
    cx: &mut App,
) -> ShellPalette {
    apply_fluent_theme(pref, backdrop, cx)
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
    fn shell_palette_resolve_covers_dark_light_and_solid() {
        let accent: Hsla = rgba(0x60cd_ffff).into();
        let dark_mica = ShellPalette::resolve(true, BackdropMode::Mica, accent);
        let dark_solid = ShellPalette::resolve(true, BackdropMode::Solid, accent);
        let light_mica = ShellPalette::resolve(false, BackdropMode::MicaAlt, accent);
        let light_solid = ShellPalette::resolve(false, BackdropMode::Solid, accent);

        assert!(dark_mica.is_dark);
        assert_eq!(dark_mica.chrome_bg, Hsla::transparent_black());
        assert_eq!(dark_solid.chrome_bg, Hsla::from(rgba(0x2020_20ff)));
        assert_eq!(dark_solid.sheet_bg, Hsla::from(rgba(0x2727_27ff)));
        assert!(dark_mica.sheet_bg.a < 1.0);
        assert!((dark_mica.accent_soft_bg.a - 0.16).abs() < 0.001);

        assert!(!light_mica.is_dark);
        assert_eq!(light_mica.chrome_bg, Hsla::transparent_black());
        assert_eq!(light_solid.chrome_bg, Hsla::from(rgba(0xf3f3_f3ff)));
        assert_eq!(light_solid.sheet_bg, Hsla::from(rgba(0xfbfb_fbff)));
        assert!(light_mica.sheet_bg.a < 1.0);
        assert!((light_mica.accent_soft_bg.a - 0.12).abs() < 0.001);
        assert_ne!(dark_solid.badge_success_fg, light_solid.badge_success_fg);
        assert_ne!(dark_solid.badge_warning_fg, light_solid.badge_warning_fg);
        assert_ne!(dark_solid.badge_danger_fg, light_solid.badge_danger_fg);
    }
}
