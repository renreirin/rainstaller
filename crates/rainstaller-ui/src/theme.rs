use gpui_kit::{
    App, Hsla, Rgba, Window, WindowBackgroundAppearance,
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

/// Palette extensions for the Mica shell's elevated content sheet.
#[derive(Clone, Copy, Debug)]
pub struct ShellPalette {
    pub chrome_bg: Hsla,
    pub sheet_bg: Hsla,
    pub sheet_border: Hsla,
    pub row_hover_bg: Hsla,
    pub active_nav_bg: Hsla,
    pub accent_bar: Hsla,
}

impl ShellPalette {
    pub fn resolve(is_dark: bool, backdrop: BackdropMode, accent: Hsla) -> Self {
        let is_mica = !matches!(backdrop, BackdropMode::Solid);
        if is_dark {
            Self {
                chrome_bg: if is_mica {
                    Hsla::transparent_black()
                } else {
                    rgba(0x2020_20ff).into()
                },
                sheet_bg: if is_mica {
                    rgba(0x2424_24dc).into()
                } else {
                    rgba(0x2828_28ff).into()
                },
                sheet_border: rgba(0xffff_ff14).into(),
                row_hover_bg: rgba(0xffff_ff0d).into(),
                active_nav_bg: rgba(0xffff_ff12).into(),
                accent_bar: accent,
            }
        } else {
            Self {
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
                row_hover_bg: rgba(0x0000_0008).into(),
                active_nav_bg: rgba(0x0000_000c).into(),
                accent_bar: accent,
            }
        }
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

/// Apply resolved theme preference, backdrop, Windows accent, and native fonts to GPUI Kit.
pub fn apply_spike_theme(pref: ThemePreference, backdrop: BackdropMode, cx: &mut App) -> ShellPalette {
    let (system_is_dark, accent_argb) = read_windows_appearance();
    let is_dark = pref.resolve_dark(system_is_dark);
    let target_mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    Theme::change(target_mode, None, cx);

    let fallback_accent: Hsla = if is_dark {
        rgba(0x60cd_ffff).into()
    } else {
        rgba(0x0067_c0ff).into()
    };
    let accent = accent_argb.map(parse_accent_argb).unwrap_or(fallback_accent);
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
    });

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
    fn parse_accent_argb_to_hsla() {
        let hsla = parse_accent_argb(0xFF00_67C0);
        let rgb = hsla.to_rgb();
        assert!((rgb.r - 0.0).abs() < 0.01);
        assert!((rgb.g - (0x67 as f32 / 255.0)).abs() < 0.01);
        assert!((rgb.b - (0xc0 as f32 / 255.0)).abs() < 0.01);
        assert!((rgb.a - 1.0).abs() < 0.01);
    }
}
