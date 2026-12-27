//! OS-specific helpers for Steam registry lookup, folder opening, and script launch.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{AppError, Result, map_io_error};

fn is_blank_path(path: &Path) -> bool {
    path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty())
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
}
