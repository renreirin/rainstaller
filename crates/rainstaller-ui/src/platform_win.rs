use std::sync::OnceLock;
#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Hsla, Rgba, Window};
use rainstaller_core::PhysicalRect;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::theme::{BackdropMode, ThemePreference};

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
pub(crate) fn read_ui_accent(is_dark: bool) -> Option<Hsla> {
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
pub(crate) fn read_ui_accent(_is_dark: bool) -> Option<Hsla> {
    None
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

/// Captured native window placement snapshot (`WINDOWPLACEMENT` + maximize/minimize flags).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPlacementSnapshot {
    pub normal_rect: PhysicalRect,
    pub maximized: bool,
    pub minimized: bool,
}

pub(crate) fn compute_placement_maximized(
    is_zoomed: bool,
    is_iconic: bool,
    restore_to_maximized: bool,
) -> bool {
    is_zoomed || (is_iconic && restore_to_maximized)
}

pub(crate) fn needs_second_dpi_placement_pass(dpi_before: u32, dpi_after: u32) -> bool {
    dpi_before != 0 && dpi_after != 0 && dpi_after != dpi_before
}

/// Offset raw monitor `rcWork` screen rectangles into Win32 `WINDOWPLACEMENT` workspace coordinates
/// by subtracting the primary monitor's `rcWork` origin.
pub(crate) fn normalize_work_areas_to_workspace(
    raw_monitors: &[(PhysicalRect, bool)],
) -> Vec<PhysicalRect> {
    let (ox, oy) = raw_monitors
        .iter()
        .find(|(_, is_primary)| *is_primary)
        .map(|(r, _)| (r.left, r.top))
        .unwrap_or((0, 0));
    raw_monitors
        .iter()
        .map(|(r, _)| PhysicalRect {
            left: r.left.saturating_sub(ox),
            top: r.top.saturating_sub(oy),
            right: r.right.saturating_sub(ox),
            bottom: r.bottom.saturating_sub(oy),
        })
        .collect()
}

#[cfg(windows)]
fn read_window_placement_hwnd(hwnd_val: isize) -> Option<WindowPlacementSnapshot> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GetWindowPlacement, IsIconic, IsZoomed, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
        },
    };
    if hwnd_val == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_val as *mut _);
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    let is_zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    let is_iconic = unsafe { IsIconic(hwnd) }.as_bool();
    let restore_to_max = (placement.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0;
    let rc = placement.rcNormalPosition;
    Some(WindowPlacementSnapshot {
        normal_rect: PhysicalRect {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        },
        maximized: compute_placement_maximized(is_zoomed, is_iconic, restore_to_max),
        minimized: is_iconic,
    })
}

/// Read Win32 `WINDOWPLACEMENT` (`rcNormalPosition`) and effective maximize/minimize state.
#[cfg(windows)]
pub fn read_window_placement(window: &Window) -> Option<WindowPlacementSnapshot> {
    read_window_placement_hwnd(window_hwnd(window)?)
}

#[cfg(not(windows))]
pub fn read_window_placement(_window: &Window) -> Option<WindowPlacementSnapshot> {
    None
}

#[cfg(windows)]
fn restore_window_placement_hwnd(hwnd_val: isize, rect: PhysicalRect, maximized: bool) -> bool {
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SetWindowPlacement, WINDOWPLACEMENT,
            },
        },
    };
    if hwnd_val == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_val as *mut _);
    let placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        showCmd: if maximized {
            SW_SHOWMAXIMIZED.0 as u32
        } else {
            SW_SHOWNORMAL.0 as u32
        },
        rcNormalPosition: RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        ..Default::default()
    };
    let dpi_before = unsafe { GetDpiForWindow(hwnd) };
    if unsafe { SetWindowPlacement(hwnd, &placement) }.is_err() {
        return false;
    }
    let dpi_after = unsafe { GetDpiForWindow(hwnd) };
    if needs_second_dpi_placement_pass(dpi_before, dpi_after) {
        let _ = unsafe { SetWindowPlacement(hwnd, &placement) };
    }
    true
}

/// Restore saved `WINDOWPLACEMENT` using a two-pass DPI check so cross-DPI monitor restores
/// preserve physical dimensions without double-scaling.
#[cfg(windows)]
pub fn restore_window_placement(window: &Window, rect: PhysicalRect, maximized: bool) -> bool {
    let Some(hwnd_val) = window_hwnd(window) else {
        return false;
    };
    restore_window_placement_hwnd(hwnd_val, rect, maximized)
}

#[cfg(not(windows))]
pub fn restore_window_placement(_window: &Window, _rect: PhysicalRect, _maximized: bool) -> bool {
    false
}

/// Enumerate active monitor work areas normalized to `WINDOWPLACEMENT` workspace coordinates.
#[cfg(windows)]
pub fn enumerate_monitor_work_areas() -> Vec<PhysicalRect> {
    use windows::Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
    };
    use windows::core::BOOL;

    unsafe extern "system" fn enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = unsafe { &mut *(data.0 as *mut Vec<(PhysicalRect, bool)>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmonitor, &mut info) }.as_bool() {
            let rc = info.rcWork;
            out.push((
                PhysicalRect {
                    left: rc.left,
                    top: rc.top,
                    right: rc.right,
                    bottom: rc.bottom,
                },
                (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
            ));
        }
        BOOL(1)
    }

    let mut raw: Vec<(PhysicalRect, bool)> = Vec::new();
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut raw as *mut Vec<(PhysicalRect, bool)> as isize),
        )
    };
    normalize_work_areas_to_workspace(&raw)
}

#[cfg(not(windows))]
pub fn enumerate_monitor_work_areas() -> Vec<PhysicalRect> {
    Vec::new()
}

/// Display a native modal error dialog (used only for fatal startup errors and panic hook).
#[cfg(windows)]
pub fn show_error_message_box(title: &str, message: &str) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        core::HSTRING,
    };
    let title_w = HSTRING::from(title);
    let message_w = HSTRING::from(message);
    let _ = unsafe { MessageBoxW(None, &message_w, &title_w, MB_OK | MB_ICONERROR) };
}

#[cfg(not(windows))]
pub fn show_error_message_box(title: &str, message: &str) {
    eprintln!("{title}: {message}");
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

/// Windows OS build number (`RtlGetVersion`) and Update Build Revision (`UBR` registry DWORD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsVersionInfo {
    pub build: u32,
    pub ubr: Option<u32>,
}

#[cfg(windows)]
fn current_os_ubr() -> Option<u32> {
    static OS_UBR: OnceLock<Option<u32>> = OnceLock::new();
    *OS_UBR.get_or_init(|| {
        use std::ffi::c_void;
        use windows::{
            Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
            core::w,
        };
        let mut ubr: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                w!("UBR"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut ubr as *mut u32).cast::<c_void>()),
                Some(&mut size),
            )
        };
        status.is_ok().then_some(ubr)
    })
}

#[cfg(not(windows))]
fn current_os_ubr() -> Option<u32> {
    None
}

/// Query the running Windows build number and UBR (cached once per process).
pub fn current_os_version() -> OsVersionInfo {
    OsVersionInfo {
        build: current_os_build(),
        ubr: current_os_ubr(),
    }
}

/// Format an `OsVersionInfo` into a strictly allowlisted diagnostics OS string.
pub fn format_os_version(info: OsVersionInfo) -> String {
    if info.build == 0 {
        return if cfg!(windows) {
            "Windows (build unknown)".to_string()
        } else {
            "non-windows".to_string()
        };
    }
    let major = if info.build >= 22000 { "11" } else { "10" };
    match info.ubr {
        Some(ubr) => format!("Windows {major} (build {}.{})", info.build, ubr),
        None => format!("Windows {major} (build {})", info.build),
    }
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
    fn adjust_colorization_accent_brightens_dark_and_darkens_light() {
        let dark = adjust_colorization_accent(0xFF5A_2D82, true);
        assert!((0.68..=0.78).contains(&dark.l), "dark.l={}", dark.l);
        assert!(dark.s <= 0.85, "dark.s={}", dark.s);

        let light = adjust_colorization_accent(0xFFC8_A2E8, false);
        assert!((0.32..=0.44).contains(&light.l), "light.l={}", light.l);
    }

    #[test]
    fn normalize_work_areas_to_workspace_offsets_by_primary_origin() {
        let raw = [
            (
                PhysicalRect {
                    left: -1920,
                    top: 0,
                    right: 0,
                    bottom: 1080,
                },
                false,
            ),
            (
                PhysicalRect {
                    left: 0,
                    top: 48,
                    right: 2560,
                    bottom: 1440,
                },
                true,
            ),
        ];
        assert_eq!(
            normalize_work_areas_to_workspace(&raw),
            vec![
                PhysicalRect {
                    left: -1920,
                    top: -48,
                    right: 0,
                    bottom: 1032,
                },
                PhysicalRect {
                    left: 0,
                    top: 0,
                    right: 2560,
                    bottom: 1392,
                },
            ]
        );
    }

    #[test]
    fn placement_maximized_and_second_dpi_pass_logic() {
        assert!(compute_placement_maximized(true, false, false));
        assert!(compute_placement_maximized(false, true, true));
        assert!(!compute_placement_maximized(false, true, false));
        assert!(!compute_placement_maximized(false, false, true));

        assert!(needs_second_dpi_placement_pass(96, 144));
        assert!(!needs_second_dpi_placement_pass(144, 144));
        assert!(!needs_second_dpi_placement_pass(0, 144));
        assert!(!needs_second_dpi_placement_pass(96, 0));
    }

    #[test]
    fn format_os_version_distinguishes_win10_win11_and_ubr() {
        assert_eq!(
            format_os_version(OsVersionInfo {
                build: 26100,
                ubr: Some(3476),
            }),
            "Windows 11 (build 26100.3476)"
        );
        assert_eq!(
            format_os_version(OsVersionInfo {
                build: 19045,
                ubr: Some(5011),
            }),
            "Windows 10 (build 19045.5011)"
        );
        assert_eq!(
            format_os_version(OsVersionInfo {
                build: 22631,
                ubr: None,
            }),
            "Windows 11 (build 22631)"
        );
        assert_eq!(
            format_os_version(OsVersionInfo {
                build: 0,
                ubr: None,
            }),
            if cfg!(windows) {
                "Windows (build unknown)"
            } else {
                "non-windows"
            }
        );
    }

    #[cfg(windows)]
    #[test]
    fn invalid_hwnd_placement_restore_returns_false_and_os_version_populated() {
        assert!(!restore_window_placement_hwnd(
            0,
            PhysicalRect {
                left: 0,
                top: 0,
                right: 1000,
                bottom: 800,
            },
            false,
        ));
        assert!(read_window_placement_hwnd(0).is_none());
        let ver = current_os_version();
        assert!(ver.build >= 10240);
    }
}
