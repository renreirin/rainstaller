//! GitHub Releases update checker and SHA-256 verified Windows self-updater.

#[cfg(test)]
use std::sync::Arc;
use std::{
    error::Error as StdError,
    fmt,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    config::{APP_VERSION, USER_AGENT},
    download::{DownloadProgress, Downloader},
    error::{AppError, Result, map_io_error},
    platform,
};

pub const RELEASE_API_URL: &str =
    "https://api.github.com/repos/renreirin/Rainstaller/releases/latest";

const EXE_ASSET_NAME: &str = "Rainstaller.exe";
const SHA256_ASSET_NAME: &str = "Rainstaller.exe.sha256";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RELEASE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SHA256_BYTES: usize = 4096;
const MAX_REDIRECTS: usize = 10;
const MAX_STAGE_ATTEMPTS: usize = 64;

static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
type LaunchFn = Arc<dyn Fn(PathBuf) -> Result<()> + Send + Sync>;

/// Result of checking GitHub Releases for a newer Rainstaller version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub notes: String,
    pub exe_url: String,
    pub sha256_url: String,
    pub published_at: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
struct RedirectValidationError {
    message: String,
    url: String,
}

impl fmt::Display for RedirectValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for RedirectValidationError {}

struct UpdateStageGuard {
    path: PathBuf,
    armed: bool,
}

impl UpdateStageGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for UpdateStageGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Checks GitHub Releases for stable updates and applies SHA-256 verified Windows swaps.
#[derive(Clone)]
pub struct Updater {
    client: reqwest::Client,
    downloader: Downloader,
    api_url: String,
    current_version: String,
    user_agent: String,
    allow_http_for_tests: bool,
    #[cfg(test)]
    launch_override: Option<LaunchFn>,
}

impl Updater {
    /// Constructs an updater enforcing `https://` on requests and redirects.
    pub fn new(
        downloader: Downloader,
        api_url: Option<&str>,
        current_version: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<Self> {
        Self::build(
            downloader,
            api_url,
            current_version,
            user_agent,
            false,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    pub fn with_test_config(
        downloader: Downloader,
        api_url: Option<&str>,
        current_version: Option<&str>,
        user_agent: Option<&str>,
        allow_http_for_tests: bool,
        launch_override: Option<LaunchFn>,
    ) -> Result<Self> {
        Self::build(
            downloader,
            api_url,
            current_version,
            user_agent,
            allow_http_for_tests,
            launch_override,
        )
    }

    fn build(
        downloader: Downloader,
        api_url: Option<&str>,
        current_version: Option<&str>,
        user_agent: Option<&str>,
        allow_http_for_tests: bool,
        #[cfg(test)] launch_override: Option<LaunchFn>,
    ) -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(build_redirect_policy(allow_http_for_tests))
            .build()
            .map_err(|err| AppError::Network(format!("build updater HTTP client: {err}")))?;

        let api_url = api_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(RELEASE_API_URL)
            .to_string();
        let current_version = current_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(APP_VERSION)
            .to_string();
        let user_agent = user_agent
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(USER_AGENT)
            .to_string();

        Ok(Self {
            client,
            downloader,
            api_url,
            current_version,
            user_agent,
            allow_http_for_tests,
            #[cfg(test)]
            launch_override,
        })
    }

    /// Queries the configured GitHub Releases endpoint for a newer stable release.
    pub async fn check(&self, token: &CancellationToken) -> Result<UpdateInfo> {
        let clean_api_url =
            validate_url(&self.api_url, "Release API URL", self.allow_http_for_tests)?;
        let body = self
            .fetch_limited(
                clean_api_url,
                MAX_RELEASE_BYTES,
                Some("application/vnd.github+json"),
                "release API",
                token,
            )
            .await?;

        let rel: GitHubRelease =
            serde_json::from_slice(&body).map_err(|err| AppError::Validation {
                message: format!("Parse release JSON: {err}"),
                details: None,
            })?;

        let mut info = UpdateInfo {
            current_version: self.current_version.clone(),
            ..Default::default()
        };
        if rel.draft || rel.prerelease {
            return Ok(info);
        }

        let release_url = {
            let trimmed = rel.html_url.trim();
            if trimmed.is_empty() {
                String::new()
            } else {
                validate_url(trimmed, "Release page URL", self.allow_http_for_tests)?.to_string()
            }
        };

        let mut exe_url = String::new();
        let mut sha256_url = String::new();
        for asset in rel.assets {
            match asset.name.as_str() {
                EXE_ASSET_NAME => {
                    exe_url = validate_url(
                        &asset.browser_download_url,
                        "Release executable URL",
                        self.allow_http_for_tests,
                    )?
                    .to_string();
                }
                SHA256_ASSET_NAME => {
                    sha256_url = validate_url(
                        &asset.browser_download_url,
                        "Release SHA-256 URL",
                        self.allow_http_for_tests,
                    )?
                    .to_string();
                }
                _ => {}
            }
        }

        let latest_version = rel.tag_name.trim().to_string();
        let is_newer = is_newer_version(&self.current_version, &latest_version)?;

        info.latest_version = latest_version;
        info.release_url = release_url;
        info.notes = rel.body;
        info.exe_url = exe_url;
        info.sha256_url = sha256_url;
        info.published_at = rel.published_at.trim().to_string();
        info.has_update = !info.exe_url.is_empty() && !info.sha256_url.is_empty() && is_newer;
        Ok(info)
    }

    /// Downloads `sha256_url`, streams `exe_url` with strict SHA-256 verification into a
    /// same-directory staging folder, writes a hidden swap script, and launches it detached.
    pub async fn apply<F>(
        &self,
        exe_url: &str,
        sha256_url: &str,
        current_exe_path: &Path,
        token: &CancellationToken,
        on_progress: F,
    ) -> Result<PathBuf>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        let clean_exe_url = validate_url(
            exe_url,
            "Executable download URL",
            self.allow_http_for_tests,
        )?;
        let clean_sha_url = validate_url(
            sha256_url,
            "SHA-256 download URL",
            self.allow_http_for_tests,
        )?;
        let clean_target = validate_target_exe_path(current_exe_path)?;
        let target_dir = clean_target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| AppError::Validation {
                message: "Invalid current executable path".into(),
                details: None,
            })?
            .to_path_buf();

        let sha_bytes = self
            .fetch_limited(clean_sha_url, MAX_SHA256_BYTES, None, "SHA-256 URL", token)
            .await?;
        let sha_text = String::from_utf8(sha_bytes).map_err(|_| AppError::Validation {
            message: "Release SHA-256 file is not valid UTF-8".into(),
            details: None,
        })?;
        let want_sha = parse_sha256_file(&sha_text)?;

        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        // Stage next to target_exe so `move /Y` stays on the same volume and fails fast if read-only.
        let stage_dir =
            tokio::task::spawn_blocking(move || create_stage_dir(&target_dir)).await??;
        let mut stage_guard = UpdateStageGuard::new(stage_dir.clone());
        let staged_exe = stage_dir.join(EXE_ASSET_NAME);

        self.downloader
            .download(
                "app-update",
                clean_exe_url.as_str(),
                &staged_exe,
                Some(&want_sha),
                token,
                on_progress,
            )
            .await?;

        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let script =
            generate_swap_script(std::process::id(), &clean_target, &staged_exe, &stage_dir);
        let script_path = stage_dir.join("rainstaller-swap.cmd");
        let script_path_write = script_path.clone();
        let token_write = token.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if token_write.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            let mut file = File::create(&script_path_write)
                .map_err(|err| map_io_error(err, &script_path_write))?;
            file.write_all(script.as_bytes())
                .map_err(|err| map_io_error(err, &script_path_write))?;
            file.sync_all()
                .map_err(|err| map_io_error(err, &script_path_write))?;
            Ok(())
        })
        .await??;

        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        #[cfg(test)]
        if let Some(launcher) = &self.launch_override {
            launcher(script_path.clone())?;
            stage_guard.disarm();
            return Ok(script_path);
        }

        platform::launch_swap_script(script_path.clone()).await?;
        stage_guard.disarm();
        Ok(script_path)
    }

    async fn fetch_limited(
        &self,
        url: Url,
        max_bytes: usize,
        accept: Option<&str>,
        label: &str,
        token: &CancellationToken,
    ) -> Result<Vec<u8>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let mut req = self
            .client
            .get(url)
            .header(reqwest::header::USER_AGENT, &self.user_agent);
        if let Some(accept_val) = accept {
            req = req.header(reqwest::header::ACCEPT, accept_val);
        }

        let resp = tokio::select! {
            biased;
            _ = token.cancelled() => return Err(AppError::Cancelled),
            res = req.send() => res.map_err(|err| map_reqwest_error(err, label, token))?,
        };

        if resp.status() != reqwest::StatusCode::OK {
            return Err(AppError::Network(format!(
                "updater: {label} returned HTTP {}",
                resp.status().as_u16()
            )));
        }

        if let Some(len) = resp.content_length()
            && len > max_bytes as u64
        {
            return Err(AppError::Validation {
                message: format!("updater: {label} response exceeds size limit"),
                details: None,
            });
        }

        let mut stream = resp.bytes_stream();
        let mut out = Vec::new();
        loop {
            let next_chunk = tokio::select! {
                biased;
                _ = token.cancelled() => return Err(AppError::Cancelled),
                item = stream.next() => item,
            };
            let Some(chunk_res) = next_chunk else {
                break;
            };
            let chunk = chunk_res.map_err(|err| map_reqwest_error(err, label, token))?;
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(AppError::Validation {
                    message: format!("updater: {label} response exceeds size limit"),
                    details: None,
                });
            }
            out.extend_from_slice(&chunk);
        }

        Ok(out)
    }
}

/// Parses a SemVer string with an optional single leading `v` or `V`.
pub fn parse_semver(raw: &str) -> Result<semver::Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    semver::Version::parse(stripped).map_err(|err| AppError::Validation {
        message: format!("Invalid version {raw:?}: {err}"),
        details: None,
    })
}

/// Returns `true` when `latest` is strictly newer than `current` under SemVer rules.
pub fn is_newer_version(current: &str, latest: &str) -> Result<bool> {
    Ok(parse_semver(latest)? > parse_semver(current)?)
}

/// Extracts and validates the SHA-256 hex digest for `Rainstaller.exe`.
pub fn parse_sha256_file(raw: &str) -> Result<String> {
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut first_line: Option<&str> = None;

    for line in clean.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if first_line.is_none() {
            first_line = Some(trimmed);
        }
        let mut fields = trimmed.split_whitespace();
        let Some(hash) = fields.next() else {
            continue;
        };
        if let Some(name_field) = fields.next() {
            let name = name_field.strip_prefix('*').unwrap_or(name_field);
            let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
            if base.eq_ignore_ascii_case(EXE_ASSET_NAME) {
                return validate_sha256_hex(hash);
            }
        }
    }

    let Some(first) = first_line else {
        return Err(AppError::Validation {
            message: "Release SHA-256 file is empty".into(),
            details: None,
        });
    };
    let hash = first.split_whitespace().next().unwrap_or("");
    validate_sha256_hex(hash)
}

/// Generates a Windows `.cmd` swap script that waits for `pid` to exit, replaces `target_exe`
/// with `staged_exe`, relaunches `target_exe` with its own directory as CWD, and cleans up.
pub fn generate_swap_script(
    pid: u32,
    target_exe: &Path,
    staged_exe: &Path,
    stage_dir: &Path,
) -> String {
    let target_dir = target_exe.parent().unwrap_or_else(|| Path::new("."));
    let safe_target = sanitize_batch_path(target_exe);
    let safe_target_dir = sanitize_batch_path(target_dir);
    let safe_staged = sanitize_batch_path(staged_exe);
    let safe_stage_dir = sanitize_batch_path(stage_dir);

    let lines = [
        "@echo off".to_string(),
        "chcp 65001 >nul".to_string(),
        "setlocal".to_string(),
        "set /a WAIT_TRIES=0".to_string(),
        ":wait_loop".to_string(),
        format!(r#"tasklist /FI "PID eq {pid}" /NH 2>nul | findstr /R "\<{pid}\>" >nul"#),
        "if not errorlevel 1 (".to_string(),
        "    set /a WAIT_TRIES+=1".to_string(),
        "    if %WAIT_TRIES% GEQ 60 goto do_swap".to_string(),
        "    ping -n 2 127.0.0.1 >nul".to_string(),
        "    goto wait_loop".to_string(),
        ")".to_string(),
        ":do_swap".to_string(),
        "set /a MOVE_TRIES=0".to_string(),
        ":move_loop".to_string(),
        format!(r#"move /Y "{safe_staged}" "{safe_target}" >nul 2>&1"#),
        "if errorlevel 1 (".to_string(),
        "    set /a MOVE_TRIES+=1".to_string(),
        "    if %MOVE_TRIES% LSS 15 (".to_string(),
        "        ping -n 2 127.0.0.1 >nul".to_string(),
        "        goto move_loop".to_string(),
        "    )".to_string(),
        ") else (".to_string(),
        format!(r#"    start "" /D "{safe_target_dir}" "{safe_target}""#),
        ")".to_string(),
        r#"cd /d "%TEMP%""#.to_string(),
        format!(
            r#"(goto) 2>nul & del /f /q "%~f0" >nul 2>&1 & rd /s /q "{safe_stage_dir}" >nul 2>&1"#
        ),
    ];
    format!("{}\r\n", lines.join("\r\n"))
}

fn create_stage_dir(parent: &Path) -> Result<PathBuf> {
    let pid = std::process::id();
    for _ in 0..MAX_STAGE_ATTEMPTS {
        let counter = STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".rainstaller-update-{pid}-{counter}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(map_io_error(err, candidate)),
        }
    }
    Err(AppError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to create unique update staging directory",
    )))
}

fn validate_sha256_hex(raw: &str) -> Result<String> {
    let sum = raw.trim().to_ascii_lowercase();
    if sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Validation {
            message: "Invalid SHA-256 checksum in release .sha256 file".into(),
            details: None,
        });
    }
    Ok(sum)
}

fn validate_url(raw_url: &str, label: &str, allow_http: bool) -> Result<Url> {
    let trimmed = raw_url.trim();
    if let Some((_, rest)) = trimmed.split_once("://")
        && rest.starts_with('/')
    {
        return Err(AppError::Validation {
            message: format!("{label} must have a non-empty host"),
            details: Some(serde_json::json!({ "url": raw_url })),
        });
    }

    let parsed = Url::parse(trimmed).map_err(|_| AppError::Validation {
        message: format!("{label} must be a valid https:// URL"),
        details: Some(serde_json::json!({ "url": raw_url })),
    })?;

    let has_host = parsed.host_str().is_some_and(|h| !h.is_empty());
    let scheme_ok = if allow_http {
        parsed.scheme().eq_ignore_ascii_case("https")
            || parsed.scheme().eq_ignore_ascii_case("http")
    } else {
        parsed.scheme().eq_ignore_ascii_case("https")
    };
    if !scheme_ok || !has_host {
        return Err(AppError::Validation {
            message: format!("{label} must be a valid https:// URL"),
            details: Some(serde_json::json!({ "url": raw_url })),
        });
    }
    Ok(parsed)
}

fn validate_target_exe_path(path: &Path) -> Result<PathBuf> {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains(['\r', '\n', '\0', '"'])
        || !path.is_absolute()
        || path.file_name().is_none()
        || path.parent().is_none()
    {
        return Err(AppError::Validation {
            message: "Invalid current executable path".into(),
            details: None,
        });
    }
    Ok(path.to_path_buf())
}

fn sanitize_batch_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace(['\r', '\n', '\0', '"'], "")
        .replace('%', "%%")
}

fn build_redirect_policy(allow_http: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        let url = attempt.url();
        let scheme = url.scheme();
        let has_host = url.host_str().is_some_and(|h| !h.is_empty());
        let scheme_ok = if allow_http {
            scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
        } else {
            scheme.eq_ignore_ascii_case("https")
        };

        if !scheme_ok || !has_host {
            let expected = if allow_http {
                "http:// or https://"
            } else {
                "https://"
            };
            let url_str = url.to_string();
            return attempt.error(RedirectValidationError {
                message: format!("updater redirect must use {expected} (got {url_str})"),
                url: url_str,
            });
        }
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(format!("stopped after {MAX_REDIRECTS} redirects"));
        }
        attempt.follow()
    })
}

fn map_reqwest_error(err: reqwest::Error, label: &str, token: &CancellationToken) -> AppError {
    if let Some(redirect_err) = find_redirect_validation_error(&err) {
        return AppError::Validation {
            message: redirect_err.message.clone(),
            details: Some(serde_json::json!({ "url": redirect_err.url })),
        };
    }
    if token.is_cancelled() {
        return AppError::Cancelled;
    }
    AppError::Network(format!("updater: {label}: {err}"))
}

fn find_redirect_validation_error<'a>(
    err: &'a (dyn StdError + 'static),
) -> Option<&'a RedirectValidationError> {
    let mut current: Option<&'a (dyn StdError + 'static)> = Some(err);
    while let Some(source) = current {
        if let Some(redirect_err) = source.downcast_ref::<RedirectValidationError>() {
            return Some(redirect_err);
        }
        current = source.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::sync::Mutex;
    use tempfile::TempDir;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    async fn read_http_head(stream: &mut tokio::net::TcpStream) -> String {
        let mut buf = [0u8; 4096];
        let mut raw = Vec::new();
        loop {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8_lossy(&raw).into_owned()
    }

    async fn spawn_router(
        routes: Vec<(&'static str, &'static str, Vec<u8>)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let routes = routes.clone();
                tokio::spawn(async move {
                    let req = read_http_head(&mut sock).await;
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some((_, status, body)) = routes.iter().find(|(p, _, _)| *p == path) {
                        let header = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    } else {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn semver_comparison_handles_prefixes_prereleases_and_invalid_inputs() {
        assert!(is_newer_version("0.1.0", "v0.2.0").expect("newer"));
        assert!(is_newer_version("v0.1.0", "V0.1.1").expect("patch"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0").expect("pre to stable"));
        assert!(!is_newer_version("0.2.0", "v0.2.0").expect("equal"));
        assert!(!is_newer_version("0.3.0", "0.2.9").expect("older"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1").expect("stable to pre"));
        assert!(matches!(
            is_newer_version("not-a-ver", "0.2.0"),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn parse_sha256_file_handles_bom_star_multiline_and_rejects_bad_input() {
        let h1 = "a".repeat(64);
        let h2 = "b".repeat(64);
        assert_eq!(
            parse_sha256_file(&format!("{h1}  Rainstaller.exe\n")).expect("standard"),
            h1
        );
        assert_eq!(
            parse_sha256_file(&format!(
                "\u{feff}{} *Rainstaller.exe\r\n",
                h2.to_ascii_uppercase()
            ))
            .expect("bom and star"),
            h2
        );
        assert_eq!(
            parse_sha256_file(&format!("{h1}  other.bin\n{h2}  rainstaller.exe\n"))
                .expect("multi-line picks exe"),
            h2
        );
        assert!(matches!(
            parse_sha256_file("   \n"),
            Err(AppError::Validation { .. })
        ));
        assert!(matches!(
            parse_sha256_file("deadbeef  Rainstaller.exe"),
            Err(AppError::Validation { .. })
        ));
        assert!(matches!(
            parse_sha256_file(&"z".repeat(64)),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn generate_swap_script_sanitizes_paths_and_contains_lifecycle_commands() {
        let script = generate_swap_script(
            4242,
            Path::new(r#"C:\Apps\100%\Rainstaller.exe"#),
            Path::new(r#"C:\Apps\100%\.rainstaller-update-1\Rainstaller.exe"#),
            Path::new(r#"C:\Apps\100%\.rainstaller-update-1"#),
        );
        assert!(script.contains("PID eq 4242"));
        assert!(script.contains("C:\\Apps\\100%%\\Rainstaller.exe"));
        assert!(script.contains(r#"move /Y "C:\Apps\100%%\.rainstaller-update-1\Rainstaller.exe" "C:\Apps\100%%\Rainstaller.exe""#));
        assert!(script.contains(r#"start "" /D "C:\Apps\100%%" "C:\Apps\100%%\Rainstaller.exe""#));
        assert!(script.contains(r#"del /f /q "%~f0""#));
        assert!(script.contains(r#"rd /s /q "C:\Apps\100%%\.rainstaller-update-1""#));
        assert!(script.contains("\r\n"));
    }

    #[tokio::test]
    async fn check_detects_newer_stable_release_and_skips_draft_prerelease_or_incomplete() {
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");

        // Newer stable release with both assets.
        let (base, srv) = spawn_router(vec![(
            "/latest",
            "200 OK",
            serde_json::to_vec(&serde_json::json!({
                "tag_name": "v0.2.0",
                "html_url": "https://example.com/releases/v0.2.0",
                "body": "Bug fixes",
                "draft": false,
                "prerelease": false,
                "published_at": "2026-12-27T00:00:00Z",
                "assets": [
                    { "name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe" },
                    { "name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256" }
                ]
            }))
            .expect("json"),
        )])
        .await;
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("{base}/latest")),
            Some("0.1.0"),
            None,
            true,
            None,
        )
        .expect("updater");
        let info = updater
            .check(&CancellationToken::new())
            .await
            .expect("check");
        assert!(info.has_update);
        assert_eq!(info.latest_version, "v0.2.0");
        assert_eq!(info.notes, "Bug fixes");
        srv.abort();

        // Draft and prerelease skipped.
        for (draft, pre) in [(true, false), (false, true)] {
            let (base, srv) = spawn_router(vec![(
                "/latest",
                "200 OK",
                serde_json::to_vec(&serde_json::json!({
                    "tag_name": "v0.9.0",
                    "draft": draft,
                    "prerelease": pre,
                    "assets": [
                        { "name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe" },
                        { "name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256" }
                    ]
                }))
                .expect("json"),
            )])
            .await;
            let updater = Updater::with_test_config(
                dl.clone(),
                Some(&format!("{base}/latest")),
                Some("0.1.0"),
                None,
                true,
                None,
            )
            .expect("updater");
            let info = updater
                .check(&CancellationToken::new())
                .await
                .expect("check");
            assert!(!info.has_update);
            assert!(info.latest_version.is_empty());
            srv.abort();
        }

        // Missing sha256 asset -> has_update is false.
        let (base, srv) = spawn_router(vec![(
            "/latest",
            "200 OK",
            serde_json::to_vec(&serde_json::json!({
                "tag_name": "v0.2.0",
                "draft": false,
                "prerelease": false,
                "assets": [
                    { "name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe" }
                ]
            }))
            .expect("json"),
        )])
        .await;
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("{base}/latest")),
            Some("0.1.0"),
            None,
            true,
            None,
        )
        .expect("updater");
        let info = updater
            .check(&CancellationToken::new())
            .await
            .expect("check");
        assert!(!info.has_update);
        srv.abort();

        // Non-HTTPS rejected in production mode.
        let prod_updater = Updater::new(dl, Some("http://example.com/latest"), Some("0.1.0"), None)
            .expect("prod updater");
        assert!(matches!(
            prod_updater.check(&CancellationToken::new()).await,
            Err(AppError::Validation { .. })
        ));
    }

    #[tokio::test]
    async fn apply_verifies_sha256_stages_script_and_cleans_up_on_mismatch_or_cancel() {
        let exe_bytes = b"MZ-fake-rainstaller-binary-v0.2.0".repeat(64);
        let good_sha = format!("{}  Rainstaller.exe\n", sha256_hex(&exe_bytes)).into_bytes();
        let bad_sha = format!("{}  Rainstaller.exe\n", "0".repeat(64)).into_bytes();
        let (base, srv) = spawn_router(vec![
            ("/Rainstaller.exe", "200 OK", exe_bytes.clone()),
            ("/good.sha256", "200 OK", good_sha),
            ("/bad.sha256", "200 OK", bad_sha),
        ])
        .await;

        let dir = TempDir::new().expect("temp dir");
        let target_exe = dir.path().join("Rainstaller.exe");
        fs::write(&target_exe, b"old-exe").expect("seed target");

        let launched: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let launched_cb = launched.clone();
        let launcher: LaunchFn = Arc::new(move |script| {
            launched_cb.lock().expect("lock").push(script);
            Ok(())
        });

        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl,
            Some(&format!("{base}/latest")),
            Some("0.1.0"),
            None,
            true,
            Some(launcher),
        )
        .expect("updater");

        // Mismatch must fail, never invoke launcher, and leave no stage dir.
        let err = updater
            .apply(
                &format!("{base}/Rainstaller.exe"),
                &format!("{base}/bad.sha256"),
                &target_exe,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect_err("mismatch must fail");
        assert!(
            matches!(err, AppError::Sha256Mismatch { .. }),
            "got {err:?}"
        );
        assert!(launched.lock().expect("lock").is_empty());
        assert_eq!(fs::read_dir(dir.path()).expect("read dir").count(), 1);

        // Cancelled token must fail and leave no stage dir.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = updater
            .apply(
                &format!("{base}/Rainstaller.exe"),
                &format!("{base}/good.sha256"),
                &target_exe,
                &cancelled,
                |_| {},
            )
            .await
            .expect_err("cancel must fail");
        assert!(matches!(err, AppError::Cancelled));
        assert!(launched.lock().expect("lock").is_empty());

        // Happy path stages exe + script, invokes launcher, keeps stage dir alive for detached script.
        let mut saw_100 = false;
        let script_path = updater
            .apply(
                &format!("{base}/Rainstaller.exe"),
                &format!("{base}/good.sha256"),
                &target_exe,
                &CancellationToken::new(),
                |p| {
                    if (p.percent - 100.0).abs() < f64::EPSILON {
                        saw_100 = true;
                    }
                },
            )
            .await
            .expect("apply ok");
        assert!(saw_100);
        assert!(script_path.exists());
        assert_eq!(
            launched.lock().expect("lock").as_slice(),
            std::slice::from_ref(&script_path)
        );
        let script = fs::read_to_string(&script_path).expect("read script");
        assert!(script.contains(&format!("PID eq {}", std::process::id())));
        srv.abort();
    }
}
