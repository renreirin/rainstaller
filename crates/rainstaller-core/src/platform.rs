//! OS-specific helpers for Steam registry lookup, folder/URL opening, and game/script launch.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{AppError, Result, map_io_error};

/// Distinguishes direct executable launch from `steam://` protocol fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOutcome {
    DirectExe,
    SteamFallback,
}

/// Result of attempting to open a mod config file via OS file association or Explorer fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenConfigOutcome {
    Opened,
    Revealed,
}

const SAFE_CONFIG_EXTENSIONS: &[&str] = &[
    "cfg",
    "ini",
    "json",
    "jsonc",
    "toml",
    "yaml",
    "yml",
    "xml",
    "txt",
    "log",
    "properties",
];

/// Returns `true` only when the final extension of `rel_path` matches the strict config allowlist.
pub fn is_safe_config_extension(rel_path: &str) -> bool {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return false;
    }
    let file_name = rel_path.rsplit(['/', '\\']).next().unwrap_or("");
    if file_name.is_empty() || file_name.ends_with(['.', ' ']) {
        return false;
    }
    let Some(ext) = Path::new(file_name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SAFE_CONFIG_EXTENSIONS.contains(&lower.as_str())
}

/// Extracts the longest non-empty relative directory prefix before any glob wildcard segment
/// (`*`, `?`, `[`), rejecting traversal (`..`), leading slashes, NUL bytes, and drive/colon syntax.
pub fn static_dir_prefix_from_glob(glob: &str) -> Option<String> {
    let trimmed = glob.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.starts_with(['/', '\\']) {
        return None;
    }
    let mut prefix_segments = Vec::new();
    let mut hit_wildcard = false;
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        if !hit_wildcard {
            if seg.contains(['*', '?', '[']) {
                hit_wildcard = true;
            } else {
                prefix_segments.push(seg);
            }
        }
    }
    if prefix_segments.is_empty() {
        None
    } else {
        Some(prefix_segments.join("/"))
    }
}

/// Validates that `game_dir` is an existing directory and `rel_path` resolves to an existing
/// regular file contained within canonical `game_dir`.
pub fn resolve_contained_file_sync(game_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    if is_blank_path(game_dir) {
        return Err(AppError::InvalidInput("game folder path is empty".into()));
    }
    let dir_meta = fs::metadata(game_dir).map_err(|err| map_io_error(err, game_dir))?;
    if !dir_meta.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "{} is not a directory",
            game_dir.display()
        )));
    }

    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.starts_with(['/', '\\']) {
        return Err(AppError::InvalidInput(format!(
            "invalid relative file path {rel_path:?}"
        )));
    }

    let base_dir = clean_dir_for_launch(game_dir);
    let mut file_path = base_dir.clone();
    let mut pushed = false;
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(AppError::InvalidInput(format!(
                "unsafe relative file path {rel_path:?}"
            )));
        }
        file_path.push(seg);
        pushed = true;
    }
    if !pushed || file_path == base_dir {
        return Err(AppError::InvalidInput(format!(
            "invalid relative file path {rel_path:?}"
        )));
    }

    let file_meta = fs::metadata(&file_path).map_err(|err| map_io_error(err, &file_path))?;
    if !file_meta.is_file() {
        return Err(AppError::InvalidInput(format!(
            "{} is not a regular file",
            file_path.display()
        )));
    }

    let canon_dir = fs::canonicalize(game_dir).map_err(|err| map_io_error(err, game_dir))?;
    let canon_file = fs::canonicalize(&file_path).map_err(|err| map_io_error(err, &file_path))?;
    if !canon_file.starts_with(&canon_dir) {
        return Err(AppError::InvalidInput(format!(
            "file {rel_path:?} escapes game folder"
        )));
    }

    Ok(file_path)
}

fn resolve_contained_dir_sync(
    clean_game_dir: &Path,
    canon_game_dir: &Path,
    rel_dir: &str,
) -> Option<PathBuf> {
    let mut candidate = clean_game_dir.to_path_buf();
    let mut pushed = false;
    for seg in rel_dir.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') || seg.contains('\0') {
            return None;
        }
        candidate.push(seg);
        pushed = true;
    }
    if !pushed {
        return None;
    }
    if !fs::metadata(&candidate).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let canon_candidate = fs::canonicalize(&candidate).ok()?;
    if canon_candidate.starts_with(canon_game_dir) {
        Some(candidate)
    } else {
        None
    }
}

/// Probes the best existing mod config directory inside `game_dir` in priority order:
/// 1. `<game_dir>/BepInEx/config`
/// 2. Parent directory of the first existing on-disk preserved `DeployedFile`
/// 3. First existing static directory prefix from `catalog_preserve_globs`
pub fn resolve_game_config_dir_sync(
    game_dir: &Path,
    deployed_preserved_rel_paths: &[&str],
    catalog_preserve_globs: &[&str],
) -> Option<PathBuf> {
    if is_blank_path(game_dir) || !fs::metadata(game_dir).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let canon_game_dir = fs::canonicalize(game_dir).ok()?;
    let clean_game_dir = clean_dir_for_launch(game_dir);

    if let Some(dir) =
        resolve_contained_dir_sync(&clean_game_dir, &canon_game_dir, "BepInEx/config")
    {
        return Some(dir);
    }

    for rel_path in deployed_preserved_rel_paths {
        let Ok(file_path) = resolve_contained_file_sync(game_dir, rel_path) else {
            continue;
        };
        let Some(parent) = file_path.parent() else {
            continue;
        };
        if fs::metadata(parent).is_ok_and(|m| m.is_dir())
            && fs::canonicalize(parent).is_ok_and(|c| c.starts_with(&canon_game_dir))
        {
            return Some(parent.to_path_buf());
        }
    }

    for glob in catalog_preserve_globs {
        let Some(prefix) = static_dir_prefix_from_glob(glob) else {
            continue;
        };
        if let Some(dir) = resolve_contained_dir_sync(&clean_game_dir, &canon_game_dir, &prefix) {
            return Some(dir);
        }
    }

    None
}

fn is_blank_path(path: &Path) -> bool {
    path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty())
}

fn clean_dir_for_launch(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        clean_windows_path(path)
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Returns true for non-empty, ASCII-digits-only, non-zero Steam App IDs.
pub fn is_valid_steam_app_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && id.bytes().any(|b| b != b'0')
}

/// Validates that `game_dir` is an existing directory and `executable` resolves to an existing
/// regular file contained within `game_dir` (rejecting traversal, drive prefixes, and symlink escapes).
pub fn resolve_game_exe_sync(game_id: &str, game_dir: &Path, executable: &str) -> Result<PathBuf> {
    if is_blank_path(game_dir) {
        return Err(AppError::GameExeMissing {
            game_id: game_id.to_string(),
            path: game_dir.to_path_buf(),
            executable: executable.to_string(),
        });
    }
    let dir_meta = fs::metadata(game_dir).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::GameExeMissing {
                game_id: game_id.to_string(),
                path: game_dir.to_path_buf(),
                executable: executable.to_string(),
            }
        } else {
            map_io_error(err, game_dir)
        }
    })?;
    if !dir_meta.is_dir() {
        return Err(AppError::GameExeMissing {
            game_id: game_id.to_string(),
            path: game_dir.to_path_buf(),
            executable: executable.to_string(),
        });
    }

    let exe_trimmed = executable.trim();
    if exe_trimmed.is_empty() || exe_trimmed.contains('\0') || exe_trimmed.starts_with(['/', '\\'])
    {
        return Err(AppError::InvalidInput(format!(
            "invalid executable path {executable:?} for {game_id}"
        )));
    }

    let launch_dir = clean_dir_for_launch(game_dir);
    let mut exe_path = launch_dir.clone();
    let mut pushed = false;
    for seg in exe_trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(AppError::InvalidInput(format!(
                "unsafe executable path {executable:?} for {game_id}"
            )));
        }
        exe_path.push(seg);
        pushed = true;
    }
    if !pushed || exe_path == launch_dir {
        return Err(AppError::InvalidInput(format!(
            "invalid executable path {executable:?} for {game_id}"
        )));
    }

    let exe_meta = fs::metadata(&exe_path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::GameExeMissing {
                game_id: game_id.to_string(),
                path: game_dir.to_path_buf(),
                executable: executable.to_string(),
            }
        } else {
            map_io_error(err, &exe_path)
        }
    })?;
    if !exe_meta.is_file() {
        return Err(AppError::GameExeMissing {
            game_id: game_id.to_string(),
            path: game_dir.to_path_buf(),
            executable: executable.to_string(),
        });
    }

    let canon_dir = fs::canonicalize(game_dir).map_err(|err| map_io_error(err, game_dir))?;
    let canon_exe = fs::canonicalize(&exe_path).map_err(|err| map_io_error(err, &exe_path))?;
    if !canon_exe.starts_with(&canon_dir) {
        return Err(AppError::InvalidInput(format!(
            "executable {executable:?} escapes game folder for {game_id}"
        )));
    }

    Ok(exe_path)
}

/// Validates game folder/exe containment, attempts detached direct spawn with `current_dir == game_dir`,
/// and falls back to `steam://rungameid/<id>` only if spawning fails and `steam_app_id` is numeric.
pub fn launch_game_sync_with<S, O>(
    game_id: &str,
    game_dir: &Path,
    executable: &str,
    steam_app_id: Option<&str>,
    mut spawn_exe: S,
    mut open_url: O,
) -> Result<LaunchOutcome>
where
    S: FnMut(&Path, &Path) -> Result<()>,
    O: FnMut(&str) -> Result<()>,
{
    let exe_path = resolve_game_exe_sync(game_id, game_dir, executable)?;
    let launch_dir = clean_dir_for_launch(game_dir);
    let spawn_err = match spawn_exe(&exe_path, &launch_dir) {
        Ok(()) => return Ok(LaunchOutcome::DirectExe),
        Err(err) => err,
    };
    if let Some(app_id) = steam_app_id.filter(|id| is_valid_steam_app_id(id)) {
        let url = format!("steam://rungameid/{app_id}");
        return open_url(&url).map(|()| LaunchOutcome::SteamFallback);
    }
    Err(spawn_err)
}

/// Validates that `path` is an existing directory and opens it in the OS file manager.
pub async fn open_folder(path: PathBuf) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        if is_blank_path(&path) {
            return Err(AppError::InvalidInput("folder path is empty".into()));
        }
        let meta = fs::metadata(&path).map_err(|err| map_io_error(err, &path))?;
        if !meta.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "{} is not a directory",
                path.display()
            )));
        }
        open_folder_os(&path)
    })
    .await?
}

/// Validates containment of `rel_path` inside `game_dir` and reveals it in File Explorer.
pub async fn reveal_in_explorer(game_dir: PathBuf, rel_path: String) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let file_path = resolve_contained_file_sync(&game_dir, &rel_path)?;
        reveal_in_explorer_os(&file_path)
    })
    .await?
}

/// Validates containment of `rel_path` inside `game_dir` and opens it with the OS default handler
/// when its extension is on the safe config allowlist; otherwise reveals it in File Explorer.
pub async fn open_config_file(game_dir: PathBuf, rel_path: String) -> Result<OpenConfigOutcome> {
    tokio::task::spawn_blocking(move || {
        let file_path = resolve_contained_file_sync(&game_dir, &rel_path)?;
        if is_safe_config_extension(&rel_path) {
            open_file_os(&file_path)?;
            Ok(OpenConfigOutcome::Opened)
        } else {
            reveal_in_explorer_os(&file_path)?;
            Ok(OpenConfigOutcome::Revealed)
        }
    })
    .await?
}

/// Returns the Steam installation path from the OS registry, or `None` if absent.
pub async fn read_steam_registry_path() -> Result<Option<PathBuf>> {
    tokio::task::spawn_blocking(read_steam_registry_path_os).await?
}

/// Starts the self-update swap script detached without waiting for exit.
pub async fn launch_swap_script(script_path: PathBuf) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        if is_blank_path(&script_path) {
            return Err(AppError::InvalidInput("swap script path is empty".into()));
        }
        launch_swap_script_os(&script_path)
    })
    .await?
}

#[cfg(windows)]
fn clean_windows_path(path: &Path) -> PathBuf {
    use std::path::Component;

    let raw = path.to_string_lossy().replace('/', "\\");
    let normalized = Path::new(&raw);
    let mut out = PathBuf::new();
    for comp in normalized.components() {
        match comp {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(raw)
    } else {
        out
    }
}

#[cfg(windows)]
fn open_folder_os(path: &Path) -> Result<()> {
    use std::process::Command;

    let clean = clean_windows_path(path);
    Command::new("explorer.exe")
        .arg(&clean)
        .spawn()
        .map_err(|err| map_io_error(err, &clean))?;
    Ok(())
}

#[cfg(not(windows))]
fn open_folder_os(_path: &Path) -> Result<()> {
    Err(AppError::InvalidInput(
        "open_folder is not supported on this OS".into(),
    ))
}

#[cfg(windows)]
struct ComGuard {
    should_uninit: bool,
}

#[cfg(windows)]
impl ComGuard {
    fn init_sta() -> Result<Self> {
        use std::io;
        use windows::Win32::{
            Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK},
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        };

        // SAFETY: Initializes STA COM for the current blocking worker thread; `CoUninitialize` is
        // called in `Drop` strictly when `S_OK` or `S_FALSE` is returned (never `RPC_E_CHANGED_MODE`).
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(AppError::Io(io::Error::other(format!(
                "CoInitializeEx failed ({hr:?})"
            ))))
        }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Matches a prior `S_OK`/`S_FALSE` `CoInitializeEx` on this same thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
struct PidlGuard(*mut windows::Win32::UI::Shell::Common::ITEMIDLIST);

#[cfg(windows)]
impl Drop for PidlGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `ILCreateFromPathW` and is freed once here.
            unsafe { windows::Win32::UI::Shell::ILFree(Some(self.0.cast_const())) };
        }
    }
}

#[cfg(windows)]
fn reveal_in_explorer_os(path: &Path) -> Result<()> {
    use std::{io, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems},
        core::PCWSTR,
    };

    let _com = ComGuard::init_sta()?;
    let clean = clean_windows_path(path);
    let path_w: Vec<u16> = clean
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `path_w` is NUL-terminated UTF-16; returned PIDL is owned by `PidlGuard`.
    let raw_pidl = unsafe { ILCreateFromPathW(PCWSTR(path_w.as_ptr())) };
    if raw_pidl.is_null() {
        return Err(AppError::Io(io::Error::other(format!(
            "ILCreateFromPathW failed for {}",
            clean.display()
        ))));
    }
    let pidl = PidlGuard(raw_pidl);
    // SAFETY: `pidl.0` is a valid non-null ITEMIDLIST; `apidl: None` (`cidl == 0`) opens the
    // item's parent folder and selects the item itself.
    unsafe { SHOpenFolderAndSelectItems(pidl.0.cast_const(), None, 0) }.map_err(|err| {
        AppError::Io(io::Error::other(format!(
            "SHOpenFolderAndSelectItems failed for {}: {err}",
            clean.display()
        )))
    })?;
    Ok(())
}

#[cfg(not(windows))]
fn reveal_in_explorer_os(_path: &Path) -> Result<()> {
    Err(AppError::InvalidInput(
        "reveal_in_explorer is not supported on this OS".into(),
    ))
}

#[cfg(windows)]
fn open_file_os(path: &Path) -> Result<()> {
    use std::{io, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{PCWSTR, w},
    };

    let _com = ComGuard::init_sta()?;
    let clean = clean_windows_path(path);
    let path_w: Vec<u16> = clean
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `w!("open")` and `path_w` are NUL-terminated UTF-16 strings; optional args are null.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res.0 as isize;
    if code <= 32 {
        return Err(AppError::Io(io::Error::other(format!(
            "failed to open file {} (ShellExecuteW code {code})",
            clean.display()
        ))));
    }
    Ok(())
}

#[cfg(not(windows))]
fn open_file_os(_path: &Path) -> Result<()> {
    Err(AppError::InvalidInput(
        "open_config_file is not supported on this OS".into(),
    ))
}

#[cfg(windows)]
pub(crate) fn spawn_game_exe_os(exe_path: &Path, game_dir: &Path) -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let clean_exe = clean_windows_path(exe_path);
    let clean_dir = clean_windows_path(game_dir);
    // Avoid CREATE_NO_WINDOW so GUI games and optional BepInEx consoles stay visible.
    Command::new(&clean_exe)
        .current_dir(&clean_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|err| map_io_error(err, &clean_exe))?;
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn spawn_game_exe_os(_exe_path: &Path, _game_dir: &Path) -> Result<()> {
    Err(AppError::InvalidInput(
        "game launch is not supported on this OS".into(),
    ))
}

#[cfg(windows)]
pub(crate) fn open_url_os(url: &str) -> Result<()> {
    use std::io;
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{PCWSTR, w},
    };

    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(AppError::InvalidInput("URL is empty or invalid".into()));
    }
    let url_w: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `w!("open")` and `url_w` are NUL-terminated UTF-16 strings; optional args are null.
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res.0 as isize;
    if code <= 32 {
        return Err(AppError::Io(io::Error::other(format!(
            "failed to open URL {trimmed:?} (ShellExecuteW code {code})"
        ))));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_url_os(_url: &str) -> Result<()> {
    Err(AppError::InvalidInput(
        "open_url is not supported on this OS".into(),
    ))
}

#[cfg(windows)]
struct RegKeyGuard(windows::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` was successfully opened by `RegOpenKeyExW` and is closed once here.
        unsafe {
            let _ = windows::Win32::System::Registry::RegCloseKey(self.0);
        }
    }
}

#[cfg(windows)]
fn read_steam_registry_path_os() -> Result<Option<PathBuf>> {
    use std::io;
    use windows::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS},
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
                RegOpenKeyExW, RegQueryValueExW,
            },
        },
        core::PCWSTR,
    };

    const SUBKEY: &str = r"Software\Valve\Steam";
    const VALUE_NAME: &str = "SteamPath";
    const MAX_QUERY_ATTEMPTS: usize = 4;

    let subkey_w: Vec<u16> = SUBKEY.encode_utf16().chain(std::iter::once(0)).collect();
    let value_w: Vec<u16> = VALUE_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey = HKEY::default();
    // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` is a valid out-pointer.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(AppError::Io(io::Error::from_raw_os_error(status.0 as i32)));
    }
    let _guard = RegKeyGuard(hkey);

    let mut val_type = REG_VALUE_TYPE::default();
    let mut cb_data: u32 = 0;
    // SAFETY: Querying size only with null data buffer.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut val_type),
            None,
            Some(&mut cb_data),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
        return Err(AppError::Io(io::Error::from_raw_os_error(status.0 as i32)));
    }
    if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
        return Err(AppError::InvalidInput(
            "SteamPath registry value is not a string".into(),
        ));
    }

    for _ in 0..MAX_QUERY_ATTEMPTS {
        let word_len = (cb_data as usize).div_ceil(2) + 1;
        let mut buf: Vec<u16> = vec![0; word_len];
        let mut read_len =
            u32::try_from(buf.len() * std::mem::size_of::<u16>()).unwrap_or(u32::MAX);
        // SAFETY: `buf` is writable for `read_len` bytes and aligned to `u16`.
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(value_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&mut read_len),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status == ERROR_MORE_DATA {
            cb_data = read_len;
            continue;
        }
        if status != ERROR_SUCCESS {
            return Err(AppError::Io(io::Error::from_raw_os_error(status.0 as i32)));
        }
        if val_type != REG_SZ && val_type != REG_EXPAND_SZ {
            return Err(AppError::InvalidInput(
                "SteamPath registry value is not a string".into(),
            ));
        }

        let words_read = ((read_len as usize) / std::mem::size_of::<u16>()).min(buf.len());
        let slice = &buf[..words_read];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let trimmed_str = String::from_utf16_lossy(&slice[..end]);
        let trimmed = trimmed_str.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        return Ok(Some(PathBuf::from(trimmed)));
    }

    Err(AppError::Io(io::Error::from_raw_os_error(
        ERROR_MORE_DATA.0 as i32,
    )))
}

#[cfg(not(windows))]
fn read_steam_registry_path_os() -> Result<Option<PathBuf>> {
    Ok(None)
}

#[cfg(windows)]
fn launch_swap_script_os(script_path: &Path) -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("cmd.exe")
        .arg("/C")
        .arg(script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| map_io_error(err, script_path))?;
    Ok(())
}

#[cfg(not(windows))]
fn launch_swap_script_os(_script_path: &Path) -> Result<()> {
    Err(AppError::InvalidInput(
        "launch_swap_script is not supported on this OS".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use tempfile::TempDir;

    #[tokio::test]
    async fn open_folder_rejects_empty_and_whitespace_paths() {
        for raw in ["", "   "] {
            let err = open_folder(PathBuf::from(raw))
                .await
                .expect_err("empty path must fail");
            assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
        }
    }

    #[tokio::test]
    async fn open_folder_rejects_missing_directory_and_regular_file() {
        let dir = TempDir::new().expect("temp dir");
        let missing = dir.path().join("does-not-exist");
        let err = open_folder(missing)
            .await
            .expect_err("missing dir must fail");
        assert!(matches!(err, AppError::Io(_)), "got {err:?}");

        let file_path = dir.path().join("plain.txt");
        std::fs::write(&file_path, b"hello").expect("write file");
        let err = open_folder(file_path)
            .await
            .expect_err("file path must fail");
        assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn read_steam_registry_path_succeeds_without_error() {
        let res = read_steam_registry_path().await;
        assert!(res.is_ok(), "registry lookup failed: {res:?}");
    }

    #[tokio::test]
    async fn launch_swap_script_rejects_empty_and_whitespace_paths() {
        for raw in ["", "   "] {
            let err = launch_swap_script(PathBuf::from(raw))
                .await
                .expect_err("empty script path must fail");
            assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
        }
    }

    #[test]
    fn launch_game_spawns_detached_with_game_dir_cwd_and_skips_fallback() {
        let dir = TempDir::new().expect("temp dir");
        let exe = dir.path().join("Game.exe");
        std::fs::write(&exe, b"bin").expect("write exe");

        let mut spawned = Vec::new();
        let mut opened = Vec::new();
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            |p, cwd| {
                spawned.push((p.to_path_buf(), cwd.to_path_buf()));
                Ok(())
            },
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect("launch ok");

        assert_eq!(outcome, LaunchOutcome::DirectExe);
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].0, exe);
        assert_eq!(spawned[0].1, dir.path());
        assert!(opened.is_empty(), "steam fallback must not run on success");
    }

    #[test]
    fn launch_game_spawn_failure_with_numeric_steam_id_falls_back_to_steam_url() {
        let dir = TempDir::new().expect("temp dir");
        std::fs::write(dir.path().join("Game.exe"), b"bin").expect("write exe");

        let mut opened = Vec::new();
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            |_, _| Err(AppError::Io(std::io::Error::other("access denied"))),
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect("fallback succeeds");

        assert_eq!(outcome, LaunchOutcome::SteamFallback);
        assert_eq!(opened, vec!["steam://rungameid/632360"]);
    }

    #[test]
    fn launch_game_spawn_failure_without_or_non_numeric_steam_id_errors_without_fallback() {
        let dir = TempDir::new().expect("temp dir");
        std::fs::write(dir.path().join("Game.exe"), b"bin").expect("write exe");

        for app_id in [None, Some(""), Some("abc"), Some("123abc"), Some("0")] {
            let mut opened = Vec::new();
            let err = launch_game_sync_with(
                "ror2",
                dir.path(),
                "Game.exe",
                app_id,
                |_, _| Err(AppError::Io(std::io::Error::other("spawn failed"))),
                |url| {
                    opened.push(url.to_string());
                    Ok(())
                },
            )
            .expect_err("must fail without valid steam app id");
            assert!(matches!(err, AppError::Io(_)), "got {err:?}");
            assert!(opened.is_empty(), "must not call fallback for {app_id:?}");
        }
    }

    #[test]
    fn launch_game_missing_or_deleted_folder_and_traversal_reject_without_fallback() {
        let dir = TempDir::new().expect("temp dir");
        let missing = dir.path().join("deleted");
        let cases: Vec<(&Path, &str)> = vec![
            (Path::new(""), "Game.exe"),
            (&missing, "Game.exe"),
            (dir.path(), "Missing.exe"),
            (dir.path(), "../outside.exe"),
            (dir.path(), "C:\\Windows\\notepad.exe"),
        ];

        for (game_dir, exe) in cases {
            let mut spawned = false;
            let mut opened = false;
            let err = launch_game_sync_with(
                "ror2",
                game_dir,
                exe,
                Some("632360"),
                |_, _| {
                    spawned = true;
                    Ok(())
                },
                |_| {
                    opened = true;
                    Ok(())
                },
            )
            .expect_err("invalid folder/exe must fail");
            assert!(
                matches!(
                    err,
                    AppError::GameExeMissing { .. } | AppError::InvalidInput(_)
                ),
                "unexpected error for ({game_dir:?}, {exe:?}): {err:?}"
            );
            assert!(!spawned, "must not spawn for ({game_dir:?}, {exe:?})");
            assert!(
                !opened,
                "must not call steam:// for ({game_dir:?}, {exe:?})"
            );
        }
    }

    #[test]
    fn safe_config_extension_allowlist_accepts_text_configs_and_rejects_executables() {
        for safe in [
            "BepInEx/config/mod.cfg",
            "BepInEx/config/mod.CFG",
            "settings.ini",
            "config/data.json",
            "config/data.jsonc",
            "config/app.toml",
            "config/a.yaml",
            "config/b.yml",
            "config/c.xml",
            "notes.txt",
            "BepInEx/LogOutput.log",
            "mod.properties",
            r"BepInEx\config\Mod.Json",
        ] {
            assert!(is_safe_config_extension(safe), "expected safe: {safe}");
        }

        for unsafe_path in [
            "",
            "   ",
            ".cfg",
            "noext",
            "run.exe",
            "mod.dll",
            "script.bat",
            "script.cmd",
            "script.ps1",
            "shortcut.lnk",
            "script.vbs",
            "tricky.cfg.exe",
            "tricky.json.bat",
            "BepInEx/config/mod.cfg ",
            "BepInEx/config/mod.cfg.",
        ] {
            assert!(
                !is_safe_config_extension(unsafe_path),
                "expected unsafe: {unsafe_path:?}"
            );
        }
    }

    #[test]
    fn static_dir_prefix_from_glob_extracts_prefix_and_rejects_unsafe_patterns() {
        assert_eq!(
            static_dir_prefix_from_glob("BepInEx/config/**"),
            Some("BepInEx/config".to_string())
        );
        assert_eq!(
            static_dir_prefix_from_glob("BepInEx/config/*.cfg"),
            Some("BepInEx/config".to_string())
        );
        assert_eq!(
            static_dir_prefix_from_glob(r"UserData\Config\mod_?.toml"),
            Some("UserData/Config".to_string())
        );
        assert_eq!(
            static_dir_prefix_from_glob("config/[ab].json"),
            Some("config".to_string())
        );
        assert_eq!(
            static_dir_prefix_from_glob("user/configs/"),
            Some("user/configs".to_string())
        );
        assert_eq!(
            static_dir_prefix_from_glob("BepInEx/config"),
            Some("BepInEx/config".to_string())
        );

        for rejected in [
            "",
            "   ",
            "*.cfg",
            "**/config.json",
            "../config/**",
            "BepInEx/../secret/**",
            "/BepInEx/config/**",
            r"\BepInEx\config\**",
            "C:/BepInEx/config/**",
            "C:config/**",
            "BepInEx/config\0/**",
        ] {
            assert_eq!(
                static_dir_prefix_from_glob(rejected),
                None,
                "expected None for {rejected:?}"
            );
        }
    }

    #[test]
    fn resolve_contained_file_sync_accepts_inner_file_and_rejects_escapes() {
        let outer = TempDir::new().expect("outer temp");
        let game_dir = outer.path().join("Game");
        let cfg_dir = game_dir.join("BepInEx").join("config");
        std::fs::create_dir_all(&cfg_dir).expect("create config dir");
        let cfg_file = cfg_dir.join("mod.cfg");
        std::fs::write(&cfg_file, b"key=1").expect("write cfg");
        let outside_file = outer.path().join("secret.cfg");
        std::fs::write(&outside_file, b"secret").expect("write outside");

        let resolved =
            resolve_contained_file_sync(&game_dir, "BepInEx/config/mod.cfg").expect("inner file");
        assert_eq!(
            std::fs::canonicalize(&resolved).unwrap(),
            std::fs::canonicalize(&cfg_file).unwrap()
        );

        for bad in [
            "",
            "   ",
            "BepInEx/config/mod.cfg\0",
            "/BepInEx/config/mod.cfg",
            r"\BepInEx\config\mod.cfg",
            "../secret.cfg",
            "BepInEx/../../secret.cfg",
            "C:\\Windows\\win.ini",
            "BepInEx/config", // directory, not regular file
            "BepInEx/config/missing.cfg",
        ] {
            assert!(
                resolve_contained_file_sync(&game_dir, bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn resolve_game_config_dir_sync_follows_priority_order() {
        let dir = TempDir::new().expect("temp");
        let game_dir = dir.path();

        // None when nothing exists.
        assert_eq!(
            resolve_game_config_dir_sync(
                game_dir,
                &["custom/sub/mod.json"],
                &["user/configs/**", "../escape/**"],
            ),
            None
        );

        // Priority 3: static directory prefix from catalog preserve globs.
        let glob_dir = game_dir.join("user").join("configs");
        std::fs::create_dir_all(&glob_dir).expect("create glob dir");
        let res3 = resolve_game_config_dir_sync(
            game_dir,
            &["custom/sub/mod.json"],
            &["missing/**", "user/configs/**"],
        )
        .expect("priority 3 match");
        assert_eq!(
            std::fs::canonicalize(&res3).unwrap(),
            std::fs::canonicalize(&glob_dir).unwrap()
        );

        // Priority 2: parent dir of first existing on-disk preserved DeployedFile beats priority 3.
        let deployed_dir = game_dir.join("custom").join("sub");
        std::fs::create_dir_all(&deployed_dir).expect("create deployed dir");
        std::fs::write(deployed_dir.join("mod.json"), b"{}").expect("write deployed cfg");
        let res2 = resolve_game_config_dir_sync(
            game_dir,
            &["missing/x.cfg", "custom/sub/mod.json"],
            &["user/configs/**"],
        )
        .expect("priority 2 match");
        assert_eq!(
            std::fs::canonicalize(&res2).unwrap(),
            std::fs::canonicalize(&deployed_dir).unwrap()
        );

        // Priority 1: <game_dir>/BepInEx/config beats priority 2 and 3.
        let bepinex_cfg = game_dir.join("BepInEx").join("config");
        std::fs::create_dir_all(&bepinex_cfg).expect("create bepinex config dir");
        let res1 =
            resolve_game_config_dir_sync(game_dir, &["custom/sub/mod.json"], &["user/configs/**"])
                .expect("priority 1 match");
        assert_eq!(
            std::fs::canonicalize(&res1).unwrap(),
            std::fs::canonicalize(&bepinex_cfg).unwrap()
        );
    }
}
