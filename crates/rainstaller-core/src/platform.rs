//! OS-specific helpers for Steam registry lookup, folder/URL opening, and game/script launch.

use std::{
    fs,
    path::{Path, PathBuf},
};

use tokio_util::sync::CancellationToken;

use crate::{
    config::{GameLaunchOptions, LaunchMode},
    error::{AppError, Result, map_io_error},
};

/// Outcome of resolving and initiating a game launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOutcome {
    DirectExe,
    Steam,
    NeedsLaunchChoice,
}

/// Active process discovered running from inside a game installation directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningProcess {
    pub executable: String,
    pub pid: u32,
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

/// Strips Windows extended-length verbatim prefixes (`\\?\UNC\` and `\\?\`).
pub(crate) fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(verbatim) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(verbatim)
    } else {
        path.to_path_buf()
    }
}

fn path_components_pure(path: &Path) -> Vec<String> {
    if is_blank_path(path) {
        return Vec::new();
    }
    let stripped = strip_verbatim_prefix(path);
    let raw = stripped.to_string_lossy();
    let normalized = if cfg!(windows) {
        raw.replace('/', "\\")
    } else {
        raw.into_owned()
    };

    let mut comps = Vec::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            std::path::Component::CurDir => {}
            other => {
                let s = other.as_os_str().to_string_lossy();
                if cfg!(windows) {
                    comps.push(s.to_lowercase());
                } else {
                    comps.push(s.into_owned());
                }
            }
        }
    }
    comps
}

fn game_dir_candidate_components(game_dir: &Path) -> Vec<Vec<String>> {
    if is_blank_path(game_dir) {
        return Vec::new();
    }
    let mut candidates = Vec::with_capacity(2);
    if let Ok(canon) = fs::canonicalize(game_dir) {
        let canon_comps = path_components_pure(&canon);
        if !canon_comps.is_empty() {
            candidates.push(canon_comps);
        }
    }
    let raw_comps = path_components_pure(game_dir);
    if !raw_comps.is_empty() && !candidates.iter().any(|c| c == &raw_comps) {
        candidates.push(raw_comps);
    }
    candidates
}

fn match_process_in_dir_candidates(
    dir_candidates: &[Vec<String>],
    pid: u32,
    proc_path: &Path,
) -> Option<RunningProcess> {
    let proc_comps = path_components_pure(proc_path);
    let matched = dir_candidates.iter().any(|dir_comps| {
        !dir_comps.is_empty()
            && proc_comps.len() > dir_comps.len()
            && proc_comps[..dir_comps.len()] == *dir_comps
    });
    if !matched {
        return None;
    }
    let executable = proc_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| proc_path.to_string_lossy().into_owned());
    Some(RunningProcess { executable, pid })
}

/// Returns the first process in `processes` whose executable image resides inside `game_dir`.
///
/// Pre-normalizes `game_dir` once (canonicalized + raw forms) and matches process image paths
/// purely via normalized path components (case-insensitively on Windows), rejecting sibling
/// prefix collisions such as `C:\Games\GTFO` vs `C:\Games\GTFO2\GTFO.exe`.
pub fn find_running_process_in_dir(
    game_dir: &Path,
    processes: &[(u32, PathBuf)],
) -> Option<RunningProcess> {
    let dir_candidates = game_dir_candidate_components(game_dir);
    if dir_candidates.is_empty() {
        return None;
    }
    for (pid, proc_path) in processes {
        if let Some(hit) = match_process_in_dir_candidates(&dir_candidates, *pid, proc_path) {
            return Some(hit);
        }
    }
    None
}

#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: `self.0` is an owned Win32 kernel handle opened by CreateToolhelp32Snapshot or OpenProcess.
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn query_process_image_path(handle: windows::Win32::Foundation::HANDLE) -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::{
        Win32::{
            Foundation::ERROR_INSUFFICIENT_BUFFER,
            System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW},
        },
        core::PWSTR,
    };

    const INITIAL_CAP: usize = 1024;
    const MAX_CAP: usize = 32_768;

    let mut cap = INITIAL_CAP;
    loop {
        let mut buf = vec![0u16; cap];
        let mut len = cap as u32;
        // SAFETY: `buf` holds `len` writable UTF-16 code units for the duration of the call.
        let res = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        match res {
            Ok(()) => {
                let actual = (len as usize).min(buf.len());
                if actual == 0 {
                    return None;
                }
                return Some(PathBuf::from(OsString::from_wide(&buf[..actual])));
            }
            Err(err) if err.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() && cap < MAX_CAP => {
                cap = (cap * 2).min(MAX_CAP);
            }
            Err(_) => return None,
        }
    }
}

/// Enumerates running Windows processes via Toolhelp and returns the first process executing from
/// inside `game_dir`. Best-effort: returns `Ok(None)` if snapshot creation fails or access is denied,
/// and `Err(AppError::Cancelled)` immediately if `token` is cancelled.
#[cfg(windows)]
pub fn find_running_game_process_os(
    game_dir: &Path,
    token: &CancellationToken,
) -> Result<Option<RunningProcess>> {
    use std::mem::size_of;
    use windows::Win32::System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };

    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let dir_candidates = game_dir_candidate_components(game_dir);
    if dir_candidates.is_empty() {
        return Ok(None);
    }

    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    // SAFETY: `CreateToolhelp32Snapshot` with `TH32CS_SNAPPROCESS` takes no pointer arguments.
    let Ok(snapshot_handle) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Ok(None);
    };
    let _snapshot = HandleGuard(snapshot_handle);

    let self_pid = std::process::id();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    // SAFETY: `entry.dwSize` is initialized to `size_of::<PROCESSENTRY32W>()` and `snapshot_handle` is valid.
    if unsafe { Process32FirstW(snapshot_handle, &mut entry) }.is_err() {
        return Ok(None);
    }

    loop {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != self_pid {
            // SAFETY: Requesting limited query access for a single PID; closed immediately by `HandleGuard`.
            if let Ok(proc_handle) =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            {
                let _proc_guard = HandleGuard(proc_handle);
                if let Some(image_path) = query_process_image_path(proc_handle)
                    && let Some(hit) =
                        match_process_in_dir_candidates(&dir_candidates, pid, &image_path)
                {
                    return Ok(Some(hit));
                }
            }
        }
        // SAFETY: `entry.dwSize` remains valid and `snapshot_handle` is live until `_snapshot` drops.
        if unsafe { Process32NextW(snapshot_handle, &mut entry) }.is_err() {
            break;
        }
    }

    Ok(None)
}

#[cfg(not(windows))]
pub fn find_running_game_process_os(
    _game_dir: &Path,
    token: &CancellationToken,
) -> Result<Option<RunningProcess>> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }
    Ok(None)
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

/// Parses custom Direct launch arguments into argv tokens using Win32 `CommandLineToArgvW`
/// quoting and backslash rules (zero shell interpolation; rejects NUL bytes and unclosed quotes).
pub fn parse_launch_args(raw: &str) -> Result<Vec<String>> {
    if raw.contains('\0') {
        return Err(AppError::InvalidInput(
            "launch arguments cannot contain NUL bytes".into(),
        ));
    }

    let mut args = Vec::new();
    let mut chars = raw.chars().peekable();

    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }

        let mut arg = String::new();
        let mut in_quotes = false;

        while let Some(&next) = chars.peek() {
            if !in_quotes && next.is_whitespace() {
                break;
            }
            let ch = chars.next().expect("peeked char");
            match ch {
                '\\' => {
                    let mut bs = 1usize;
                    while chars.peek() == Some(&'\\') {
                        chars.next();
                        bs += 1;
                    }
                    if chars.peek() == Some(&'"') {
                        for _ in 0..(bs / 2) {
                            arg.push('\\');
                        }
                        chars.next();
                        if bs % 2 == 1 {
                            arg.push('"');
                        } else if in_quotes && chars.peek() == Some(&'"') {
                            chars.next();
                            arg.push('"');
                        } else {
                            in_quotes = !in_quotes;
                        }
                    } else {
                        for _ in 0..bs {
                            arg.push('\\');
                        }
                    }
                }
                '"' => {
                    if in_quotes && chars.peek() == Some(&'"') {
                        chars.next();
                        arg.push('"');
                    } else {
                        in_quotes = !in_quotes;
                    }
                }
                other => {
                    arg.push(other);
                }
            }
        }

        if in_quotes {
            return Err(AppError::InvalidInput(
                "unclosed quote in launch arguments".into(),
            ));
        }
        args.push(arg);
    }

    Ok(args)
}

/// Validates game folder/exe containment and resolves launch execution according to the game's
/// configured [`LaunchMode`], custom Direct arguments, and Steam library ownership.
#[allow(clippy::too_many_arguments)]
pub fn launch_game_sync_with<S, O>(
    game_id: &str,
    game_dir: &Path,
    executable: &str,
    steam_app_id: Option<&str>,
    launch_options: &GameLaunchOptions,
    is_steam_managed: bool,
    mut spawn_exe: S,
    mut open_url: O,
) -> Result<LaunchOutcome>
where
    S: FnMut(&Path, &Path, &[String]) -> Result<()>,
    O: FnMut(&str) -> Result<()>,
{
    let exe_path = resolve_game_exe_sync(game_id, game_dir, executable)?;
    let launch_dir = clean_dir_for_launch(game_dir);
    let valid_steam_id = steam_app_id.filter(|id| is_valid_steam_app_id(id));

    match launch_options.mode {
        LaunchMode::Steam => {
            if let Some(app_id) = valid_steam_id {
                let url = format!("steam://rungameid/{app_id}");
                open_url(&url).map(|()| LaunchOutcome::Steam)
            } else {
                let tokens = parse_launch_args(&launch_options.args)?;
                spawn_exe(&exe_path, &launch_dir, &tokens).map(|()| LaunchOutcome::DirectExe)
            }
        }
        LaunchMode::Direct => {
            let tokens = parse_launch_args(&launch_options.args)?;
            spawn_exe(&exe_path, &launch_dir, &tokens).map(|()| LaunchOutcome::DirectExe)
        }
        LaunchMode::Auto => match valid_steam_id {
            None => {
                let tokens = parse_launch_args(&launch_options.args)?;
                spawn_exe(&exe_path, &launch_dir, &tokens).map(|()| LaunchOutcome::DirectExe)
            }
            Some(app_id) if is_steam_managed => {
                let url = format!("steam://rungameid/{app_id}");
                open_url(&url).map(|()| LaunchOutcome::Steam)
            }
            Some(_) => Ok(LaunchOutcome::NeedsLaunchChoice),
        },
    }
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
pub(crate) fn spawn_game_exe_os(exe_path: &Path, game_dir: &Path, args: &[String]) -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let clean_exe = clean_windows_path(exe_path);
    let clean_dir = clean_windows_path(game_dir);
    // Avoid CREATE_NO_WINDOW so GUI games and optional BepInEx consoles stay visible.
    Command::new(&clean_exe)
        .args(args)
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
pub(crate) fn spawn_game_exe_os(
    _exe_path: &Path,
    _game_dir: &Path,
    _args: &[String],
) -> Result<()> {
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
    fn parse_launch_args_follows_win32_command_line_rules() {
        assert_eq!(parse_launch_args("").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_launch_args("   \t\r\n  ").unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            parse_launch_args(r"-dir C:\Games\GTFO --fullscreen").unwrap(),
            vec!["-dir", r"C:\Games\GTFO", "--fullscreen"]
        );
        assert_eq!(
            parse_launch_args(r#"--log "my log file.txt" --cfg="C:\My Games\cfg.ini""#).unwrap(),
            vec!["--log", "my log file.txt", r"--cfg=C:\My Games\cfg.ini"]
        );
        // 2n backslashes before '"' emit n backslashes + toggle quote;
        // 2n+1 emit n backslashes + literal '"'; backslashes not preceding '"' stay literal.
        assert_eq!(
            parse_launch_args(r#""C:\My Games\GTFO\\" "say \"hi\"" "\\server\share" """#).unwrap(),
            vec![r"C:\My Games\GTFO\", r#"say "hi""#, r"\\server\share", "",]
        );
        // Doubled quotes inside a quoted argument emit a literal '"' and remain quoted.
        assert_eq!(
            parse_launch_args(r#""a""b" """" "C:\Games\\""x""#).unwrap(),
            vec![r#"a"b"#, "\"", r#"C:\Games\"x"#]
        );
    }

    #[test]
    fn parse_launch_args_rejects_unclosed_quote_and_nul() {
        for bad in [
            "\"unterminated",
            r#"--path "C:\Games\""#,
            "--arg\0evil",
            "\"ok\" \0",
        ] {
            let err = parse_launch_args(bad).expect_err("must reject invalid args");
            assert!(
                matches!(err, AppError::InvalidInput(_)),
                "expected InvalidInput for {bad:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn launch_game_matrix_covers_auto_steam_and_direct_modes() {
        use crate::config::{GameLaunchOptions, LaunchMode};

        let dir = TempDir::new().expect("temp dir");
        let exe = dir.path().join("Game.exe");
        std::fs::write(&exe, b"bin").expect("write exe");

        // 1. Direct mode spawns exe with parsed args and does NOT fall back to Steam on spawn error.
        let mut spawned = Vec::new();
        let mut opened = Vec::new();
        let opts = GameLaunchOptions {
            mode: LaunchMode::Direct,
            args: r#"-dir C:\Games\GTFO --log "my log.txt""#.into(),
        };
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            &opts,
            true,
            |p, cwd, args| {
                spawned.push((p.to_path_buf(), cwd.to_path_buf(), args.to_vec()));
                Ok(())
            },
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect("direct launch ok");
        assert_eq!(outcome, LaunchOutcome::DirectExe);
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].0, exe);
        assert_eq!(spawned[0].1, dir.path());
        assert_eq!(
            spawned[0].2,
            vec!["-dir", r"C:\Games\GTFO", "--log", "my log.txt"]
        );
        assert!(opened.is_empty());

        let direct_err = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            &opts,
            true,
            |_, _, _| Err(AppError::Io(std::io::Error::other("spawn failed"))),
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect_err("direct spawn error must not fall back to steam");
        assert!(matches!(direct_err, AppError::Io(_)));
        assert!(opened.is_empty());

        // 2. Steam mode with valid steam_app_id opens steam://rungameid/<id>.
        let steam_opts = GameLaunchOptions {
            mode: LaunchMode::Steam,
            args: String::new(),
        };
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            &steam_opts,
            false,
            |_, _, _| panic!("steam mode must not spawn exe"),
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect("steam launch ok");
        assert_eq!(outcome, LaunchOutcome::Steam);
        assert_eq!(opened, vec!["steam://rungameid/632360"]);
        opened.clear();

        // 3. Steam mode without valid steam_app_id falls back to DirectExe.
        let mut fallback_args = Vec::new();
        let outcome = launch_game_sync_with(
            "nonsteam",
            dir.path(),
            "Game.exe",
            None,
            &GameLaunchOptions {
                mode: LaunchMode::Steam,
                args: "--fast".into(),
            },
            false,
            |_, _, args| {
                fallback_args = args.to_vec();
                Ok(())
            },
            |_| panic!("no steam url without app id"),
        )
        .expect("steam without app id falls back to direct");
        assert_eq!(outcome, LaunchOutcome::DirectExe);
        assert_eq!(fallback_args, vec!["--fast"]);

        // 4. Auto mode: no steam_app_id -> DirectExe with args.
        let auto_opts = GameLaunchOptions {
            mode: LaunchMode::Auto,
            args: "--windowed".into(),
        };
        let mut auto_args = Vec::new();
        let outcome = launch_game_sync_with(
            "nonsteam",
            dir.path(),
            "Game.exe",
            None,
            &auto_opts,
            false,
            |_, _, args| {
                auto_args = args.to_vec();
                Ok(())
            },
            |_| panic!("must not open steam url"),
        )
        .expect("auto non-steam ok");
        assert_eq!(outcome, LaunchOutcome::DirectExe);
        assert_eq!(auto_args, vec!["--windowed"]);

        // 5. Auto mode: valid steam_app_id + steam_managed -> Steam.
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            &auto_opts,
            true,
            |_, _, _| panic!("steam-managed auto must not spawn exe"),
            |url| {
                opened.push(url.to_string());
                Ok(())
            },
        )
        .expect("auto steam ok");
        assert_eq!(outcome, LaunchOutcome::Steam);
        assert_eq!(opened, vec!["steam://rungameid/632360"]);
        opened.clear();

        // 6. Auto mode: valid steam_app_id + !steam_managed -> NeedsLaunchChoice (no spawn/open).
        let outcome = launch_game_sync_with(
            "ror2",
            dir.path(),
            "Game.exe",
            Some("632360"),
            &auto_opts,
            false,
            |_, _, _| panic!("needs choice must not spawn"),
            |_| panic!("needs choice must not open url"),
        )
        .expect("auto needs choice ok");
        assert_eq!(outcome, LaunchOutcome::NeedsLaunchChoice);
    }

    #[test]
    fn launch_game_missing_or_deleted_folder_and_traversal_reject_without_fallback() {
        use crate::config::GameLaunchOptions;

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
                &GameLaunchOptions::default(),
                true,
                |_, _, _| {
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

    #[test]
    fn find_running_process_in_dir_matches_direct_and_nested_child_case_insensitively() {
        let processes = vec![
            (100, PathBuf::from(r"C:\Windows\System32\notepad.exe")),
            (2048, PathBuf::from(r"c:\games\gtfo\bin\helper.exe")),
            (4096, PathBuf::from(r"C:\Games\GTFO\GTFO.exe")),
        ];
        let hit = find_running_process_in_dir(Path::new(r"C:\Games\GTFO"), &processes)
            .expect("must match child process");
        assert_eq!(
            hit,
            RunningProcess {
                executable: "helper.exe".to_string(),
                pid: 2048,
            }
        );

        let verbatim_hit = find_running_process_in_dir(Path::new(r"\\?\C:\Games\GTFO"), &processes)
            .expect("verbatim game_dir must match normal process path");
        assert_eq!(verbatim_hit, hit);
    }

    #[test]
    fn find_running_process_in_dir_rejects_sibling_prefix_and_empty_dir() {
        let processes = vec![
            (101, PathBuf::from(r"C:\Games\GTFO2\GTFO.exe")),
            (102, PathBuf::from(r"C:\Games\GTFO_backup\GTFO.exe")),
            (103, PathBuf::from(r"C:\Games\GTFO")),
        ];
        assert_eq!(
            find_running_process_in_dir(Path::new(r"C:\Games\GTFO"), &processes),
            None
        );
        assert_eq!(find_running_process_in_dir(Path::new(""), &processes), None);
        assert_eq!(
            find_running_process_in_dir(Path::new("   "), &processes),
            None
        );
    }

    #[test]
    fn strip_verbatim_prefix_handles_drive_unc_and_regular_paths() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Games\GTFO")),
            PathBuf::from(r"C:\Games\GTFO")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\GTFO")),
            PathBuf::from(r"\\server\share\GTFO")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Games\GTFO")),
            PathBuf::from(r"C:\Games\GTFO")
        );
    }

    #[test]
    fn find_running_game_process_os_returns_cancelled_when_token_pre_cancelled() {
        let token = tokio_util::sync::CancellationToken::new();
        token.cancel();
        let err = find_running_game_process_os(Path::new(r"C:\Games\GTFO"), &token)
            .expect_err("pre-cancelled token must abort process scan");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
    }

    #[test]
    fn find_running_process_in_dir_matches_canonical_and_non_canonical_without_disk_exe() {
        let dir = TempDir::new().expect("temp dir");
        let canon_dir = std::fs::canonicalize(dir.path()).expect("canonicalize");
        let plain_canon = strip_verbatim_prefix(&canon_dir);

        // Process executable does not exist on disk; matching must use pure normalized components.
        let ghost_exe = plain_canon.join("Sub").join("GhostGame.exe");
        let hit = find_running_process_in_dir(dir.path(), &[(7777, ghost_exe.clone())])
            .expect("raw game_dir must match non-existent canonical child");
        assert_eq!(
            hit,
            RunningProcess {
                executable: "GhostGame.exe".to_string(),
                pid: 7777,
            }
        );

        let verbatim_ghost = canon_dir.join("Sub").join("GhostGame.exe");
        let hit_verbatim = find_running_process_in_dir(&canon_dir, &[(8888, verbatim_ghost)])
            .expect("canonical verbatim game_dir must match verbatim child");
        assert_eq!(
            hit_verbatim,
            RunningProcess {
                executable: "GhostGame.exe".to_string(),
                pid: 8888,
            }
        );

        let hit_plain = find_running_process_in_dir(&canon_dir, &[(9999, ghost_exe)])
            .expect("canonical verbatim game_dir must match non-verbatim child");
        assert_eq!(
            hit_plain,
            RunningProcess {
                executable: "GhostGame.exe".to_string(),
                pid: 9999,
            }
        );
    }
}
