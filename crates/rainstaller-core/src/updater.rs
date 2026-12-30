//! GitHub Releases update checker and SHA-256 verified Windows self-updater.

#[cfg(test)]
use std::sync::Arc;
use std::{
    error::Error as StdError,
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    config::{APP_VERSION, USER_AGENT},
    download::{DownloadProgress, Downloader},
    error::{AppError, Result, map_io_error},
    platform,
    updater_state::PendingUpdate,
};

pub const RELEASE_API_URL: &str =
    "https://api.github.com/repos/renreirin/Rainstaller/releases/latest";

pub(crate) const EXE_ASSET_NAME: &str = "Rainstaller.exe";
const SHA256_ASSET_NAME: &str = "Rainstaller.exe.sha256";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RELEASE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SHA256_BYTES: usize = 4096;
const MAX_REDIRECTS: usize = 10;
const MAX_STAGE_ATTEMPTS: usize = 64;
const AUTO_CHECK_SUCCESS_INTERVAL_SECS: i64 = 6 * 3600;
const AUTO_CHECK_FAILURE_INTERVAL_SECS: i64 = 3600;

static STAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
type LaunchFn = Arc<dyn Fn(PathBuf) -> Result<()> + Send + Sync>;

/// Lifecycle status of the self-updater emitted over [`crate::CoreEvent::AppUpdateStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "status", content = "data", rename_all = "camelCase")]
pub enum AppUpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate {
        checked_at: Option<i64>,
    },
    Available(UpdateInfo),
    Downloading {
        info: UpdateInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Ready(PendingUpdate),
    Installing,
    Failed {
        message: String,
        retryable_info: Option<UpdateInfo>,
    },
}

pub(crate) enum CheckOutcome {
    NotModified,
    Modified {
        info: UpdateInfo,
        etag: Option<String>,
    },
}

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

pub(crate) struct UpdateStageGuard {
    path: PathBuf,
    armed: bool,
}

impl UpdateStageGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    pub(crate) fn disarm(&mut self) {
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
            .connect_timeout(CONNECT_TIMEOUT)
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

    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    /// Queries the configured GitHub Releases endpoint for a newer stable release.
    pub async fn check(&self, token: &CancellationToken) -> Result<UpdateInfo> {
        match self.check_with_etag(None, token).await? {
            CheckOutcome::Modified { info, .. } => Ok(info),
            CheckOutcome::NotModified => Err(AppError::Network(
                "updater: release API returned unexpected HTTP 304".into(),
            )),
        }
    }

    pub(crate) async fn check_with_etag(
        &self,
        if_none_match: Option<&str>,
        token: &CancellationToken,
    ) -> Result<CheckOutcome> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let clean_api_url =
            validate_url(&self.api_url, "Release API URL", self.allow_http_for_tests)?;
        let mut req = self
            .client
            .get(clean_api_url)
            .header(reqwest::header::USER_AGENT, &self.user_agent)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json");
        if let Some(etag) = if_none_match.map(str::trim).filter(|s| !s.is_empty()) {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag);
        }

        let resp = tokio::select! {
            biased;
            _ = token.cancelled() => return Err(AppError::Cancelled),
            res = req.send() => res.map_err(|err| map_reqwest_error(err, "release API", token))?,
        };

        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(CheckOutcome::NotModified);
        }
        if resp.status() != reqwest::StatusCode::OK {
            return Err(AppError::Network(format!(
                "updater: release API returned HTTP {}",
                resp.status().as_u16()
            )));
        }

        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let body = read_limited_body(resp, MAX_RELEASE_BYTES, "release API", token).await?;
        let info = self.parse_release_info(&body)?;
        Ok(CheckOutcome::Modified { info, etag })
    }

    fn parse_release_info(&self, body: &[u8]) -> Result<UpdateInfo> {
        let rel: GitHubRelease =
            serde_json::from_slice(body).map_err(|err| AppError::Validation {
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

    pub(crate) async fn fetch_sha256(
        &self,
        sha256_url: &str,
        token: &CancellationToken,
    ) -> Result<String> {
        let clean_sha_url = validate_url(
            sha256_url,
            "SHA-256 download URL",
            self.allow_http_for_tests,
        )?;
        let sha_bytes = self
            .fetch_limited(clean_sha_url, MAX_SHA256_BYTES, None, "SHA-256 URL", token)
            .await?;
        let sha_text = String::from_utf8(sha_bytes).map_err(|_| AppError::Validation {
            message: "Release SHA-256 file is not valid UTF-8".into(),
            details: None,
        })?;
        parse_sha256_file(&sha_text)
    }

    pub(crate) async fn download_exe<F>(
        &self,
        exe_url: &str,
        dest_path: &Path,
        expected_sha256: &str,
        token: &CancellationToken,
        on_progress: F,
    ) -> Result<(u64, String)>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        let clean_exe_url = validate_url(
            exe_url,
            "Executable download URL",
            self.allow_http_for_tests,
        )?;
        self.downloader
            .download(
                "app-update",
                clean_exe_url.as_str(),
                dest_path,
                Some(expected_sha256),
                token,
                on_progress,
            )
            .await
    }

    pub(crate) async fn launch_swap(&self, script_path: PathBuf) -> Result<()> {
        #[cfg(test)]
        if let Some(launcher) = &self.launch_override {
            return launcher(script_path);
        }

        platform::launch_swap_script(script_path).await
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

        read_limited_body(resp, max_bytes, label, token).await
    }
}

async fn read_limited_body(
    resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
    token: &CancellationToken,
) -> Result<Vec<u8>> {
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

/// Returns `true` when an automatic update check is due based on the last check timestamp
/// and whether the last check succeeded (6h cadence after success, 1h after failure).
pub fn is_auto_check_due(last_check_unix: Option<i64>, last_check_ok: bool, now_unix: i64) -> bool {
    let Some(last) = last_check_unix else {
        return true;
    };
    let interval = if last_check_ok {
        AUTO_CHECK_SUCCESS_INTERVAL_SECS
    } else {
        AUTO_CHECK_FAILURE_INTERVAL_SECS
    };
    now_unix.saturating_sub(last) >= interval
}

/// Returns `true` when automatic background update checks are enabled for this build.
pub fn auto_update_enabled_for_build(is_debug: bool, env_override: Option<&str>) -> bool {
    !is_debug || env_override.map(str::trim) == Some("1")
}

/// Streams a file and verifies its SHA-256 digest against `expected_hex`.
/// Returns `Ok(false)` on missing file, malformed hex, or hash mismatch.
pub(crate) fn verify_file_sha256(
    path: &Path,
    expected_hex: &str,
    token: Option<&CancellationToken>,
) -> Result<bool> {
    if token.is_some_and(CancellationToken::is_cancelled) {
        return Err(AppError::Cancelled);
    }
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(map_io_error(err, path)),
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if token.is_some_and(CancellationToken::is_cancelled) {
            return Err(AppError::Cancelled);
        }
        let n = file.read(&mut buf).map_err(|err| map_io_error(err, path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()) == expected)
}

/// Verifies a cached executable strictly against `expected_hex`, returning
/// `AppError::NotFound` if missing or `AppError::Sha256Mismatch` on digest mismatch.
pub(crate) fn verify_cached_exe_strict(path: &Path, expected_hex: &str) -> Result<()> {
    let expected = validate_sha256_hex(expected_hex)?;
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(AppError::NotFound {
                resource: "pending_update".into(),
                message: "Cached update executable is missing".into(),
            });
        }
        Err(err) => return Err(map_io_error(err, path)),
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|err| map_io_error(err, path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected {
        return Err(AppError::Sha256Mismatch {
            mod_id: "app-update".into(),
            expected,
            actual,
        });
    }
    Ok(())
}

/// Copies `src` to `dst` in 64 KiB chunks while computing SHA-256 on the fly, syncs `dst`,
/// and verifies the digest matches `expected_sha256`. Removes `dst` on mismatch or I/O error.
pub fn stage_verified_copy(src: &Path, dst: &Path, expected_sha256: &str) -> Result<()> {
    let expected = validate_sha256_hex(expected_sha256)?;
    let mut reader = File::open(src).map_err(|err| map_io_error(err, src))?;
    let mut writer = File::create(dst).map_err(|err| map_io_error(err, dst))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];

    let copy_res: Result<String> = (|| {
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| map_io_error(err, src))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .map_err(|err| map_io_error(err, dst))?;
            hasher.update(&buf[..n]);
        }
        writer.sync_all().map_err(|err| map_io_error(err, dst))?;
        Ok(hex::encode(hasher.finalize()))
    })();

    // Close destination handle before potential removal (required on Windows).
    drop(writer);

    match copy_res {
        Ok(actual) if actual == expected => Ok(()),
        Ok(actual) => {
            let _ = fs::remove_file(dst);
            Err(AppError::Sha256Mismatch {
                mod_id: "app-update".into(),
                expected,
                actual,
            })
        }
        Err(err) => {
            let _ = fs::remove_file(dst);
            Err(err)
        }
    }
}

pub(crate) fn sanitize_version_for_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty()
        || stripped.contains("..")
        || stripped.starts_with('.')
        || stripped.ends_with('.')
        || !stripped
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
    {
        return Err(AppError::Validation {
            message: format!("Invalid release version for cached filename: {raw:?}"),
            details: None,
        });
    }
    Ok(stripped.to_string())
}

/// Compares two version strings after normalizing optional leading `v`/`V` prefixes,
/// preferring SemVer equality and falling back to case-insensitive trimmed comparison
/// for non-SemVer tags.
pub(crate) fn versions_equal(a: &str, b: &str) -> bool {
    match (parse_semver(a), parse_semver(b)) {
        (Ok(va), Ok(vb)) => va == vb,
        _ => {
            fn norm(s: &str) -> &str {
                let t = s.trim();
                t.strip_prefix('v')
                    .or_else(|| t.strip_prefix('V'))
                    .unwrap_or(t)
            }
            norm(a).eq_ignore_ascii_case(norm(b))
        }
    }
}

pub(crate) fn evaluate_cached_release(current_version: &str, cached: &UpdateInfo) -> UpdateInfo {
    let mut info = cached.clone();
    info.current_version = current_version.to_string();
    let is_newer = is_newer_version(current_version, &info.latest_version).unwrap_or(false);
    info.has_update = !info.exe_url.is_empty() && !info.sha256_url.is_empty() && is_newer;
    info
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
        format!(r#"    start "" /D "{safe_target_dir}" "{safe_target}" --updated"#),
        ")".to_string(),
        r#"cd /d "%TEMP%""#.to_string(),
        format!(
            r#"(goto) 2>nul & del /f /q "%~f0" >nul 2>&1 & rd /s /q "{safe_stage_dir}" >nul 2>&1"#
        ),
    ];
    format!("{}\r\n", lines.join("\r\n"))
}

pub(crate) fn create_stage_dir(parent: &Path) -> Result<PathBuf> {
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

pub(crate) fn validate_target_exe_path(path: &Path) -> Result<PathBuf> {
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

    #[test]
    fn auto_check_due_uses_6h_success_and_1h_failure_intervals() {
        let now = 1_800_000_000i64;
        assert!(is_auto_check_due(None, true, now));
        assert!(is_auto_check_due(None, false, now));

        // Success interval: 6 hours (21_600s).
        assert!(!is_auto_check_due(Some(now - 21_599), true, now));
        assert!(is_auto_check_due(Some(now - 21_600), true, now));
        assert!(is_auto_check_due(Some(now - 30_000), true, now));

        // Failure interval: 1 hour (3_600s).
        assert!(!is_auto_check_due(Some(now - 3_599), false, now));
        assert!(is_auto_check_due(Some(now - 3_600), false, now));
        assert!(is_auto_check_due(Some(now - 7_200), false, now));

        // Backward clock skew (last_check_unix in the future) is not due.
        assert!(!is_auto_check_due(Some(now + 120), true, now));
        assert!(!is_auto_check_due(Some(now + 120), false, now));
    }

    #[test]
    fn auto_update_disabled_in_debug_unless_env_override_set() {
        assert!(auto_update_enabled_for_build(false, None));
        assert!(auto_update_enabled_for_build(false, Some("0")));
        assert!(!auto_update_enabled_for_build(true, None));
        assert!(!auto_update_enabled_for_build(true, Some("")));
        assert!(!auto_update_enabled_for_build(true, Some("0")));
        assert!(!auto_update_enabled_for_build(true, Some("true")));
        assert!(auto_update_enabled_for_build(true, Some("1")));
        assert!(auto_update_enabled_for_build(true, Some(" 1 ")));
    }

    #[tokio::test]
    async fn restore_pending_update_accepts_valid_sha256_and_purges_stale_or_corrupt_cache() {
        use crate::{
            CoreEngine, CoreEvent,
            updater_state::{PendingUpdate, UpdaterCacheState},
        };

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(dl.clone(), None, Some("0.1.4"), None, true, None)
            .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);
        let mut events = engine.subscribe_events();

        // 1. No pending update -> Idle.
        assert_eq!(engine.restore_pending_update().await, AppUpdateStatus::Idle);

        // 2. Valid pending update (newer + matching SHA-256) -> Ready.
        let payload = b"MZ-valid-update-0.2.0";
        let pending_valid = PendingUpdate {
            version: "0.2.0".into(),
            sha256: sha256_hex(payload),
            size_bytes: payload.len() as u64,
            exe_filename: "Rainstaller-0.2.0.exe".into(),
            notes: "New release".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
            release_url: "https://example.com/releases/v0.2.0".into(),
        };
        let exe_path = engine.updater_store().pending_exe_path(&pending_valid);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, payload).expect("write exe");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                pending: Some(pending_valid.clone()),
                ..Default::default()
            })
            .await
            .expect("save state");

        assert_eq!(
            engine.restore_pending_update().await,
            AppUpdateStatus::Ready(pending_valid.clone())
        );
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::AppUpdateStatus(AppUpdateStatus::Ready(p))) if p == pending_valid
        ));

        // 3. Corrupt SHA-256 -> deletes bad exe, clears pending, emits & returns Idle.
        fs::write(&exe_path, b"corrupted-bytes").expect("corrupt exe");
        assert_eq!(engine.restore_pending_update().await, AppUpdateStatus::Idle);
        assert!(!exe_path.exists(), "corrupt exe must be deleted");
        assert!(engine.updater_store().load_async().await.pending.is_none());
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::AppUpdateStatus(AppUpdateStatus::Idle))
        ));

        // 4. Stale pending version (<= current_version) -> deletes exe, cleans old exes, emits Idle.
        let stale_payload = b"MZ-stale-0.1.4";
        let pending_stale = PendingUpdate {
            version: "0.1.4".into(),
            sha256: sha256_hex(stale_payload),
            size_bytes: stale_payload.len() as u64,
            exe_filename: "Rainstaller-0.1.4.exe".into(),
            notes: "Old".into(),
            published_at: None,
            release_url: "https://example.com/releases/v0.1.4".into(),
        };
        let stale_path = engine.updater_store().pending_exe_path(&pending_stale);
        let stray_old = engine
            .updater_store()
            .updates_dir()
            .join("Rainstaller-0.1.3.exe");
        fs::write(&stale_path, stale_payload).expect("write stale exe");
        fs::write(&stray_old, b"stray").expect("write stray exe");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                pending: Some(pending_stale),
                ..Default::default()
            })
            .await
            .expect("save stale");

        assert_eq!(engine.restore_pending_update().await, AppUpdateStatus::Idle);
        assert!(!stale_path.exists(), "stale exe must be deleted");
        assert!(!stray_old.exists(), "old cached exes must be cleaned up");
        assert!(engine.updater_store().load_async().await.pending.is_none());
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::AppUpdateStatus(AppUpdateStatus::Idle))
        ));
    }

    #[tokio::test]
    async fn check_sends_etag_and_handles_304_not_modified_and_skips_etag_when_cached_release_missing()
     {
        use crate::{CoreEngine, updater_state::UpdaterCacheState};

        let seen_if_none_match: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = seen_if_none_match.clone();
        let release_json = serde_json::to_vec(&serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://example.com/releases/v0.2.0",
            "body": "## Notes\n- Faster checks",
            "draft": false,
            "prerelease": false,
            "published_at": "2026-12-29T00:00:00Z",
            "assets": [
                { "name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe" },
                { "name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256" }
            ]
        }))
        .expect("json");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body_for_srv = release_json.clone();
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let seen_cb = seen_cb.clone();
                let body = body_for_srv.clone();
                tokio::spawn(async move {
                    let req = read_http_head(&mut sock).await;
                    let inm = req.lines().find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("if-none-match")
                            .then(|| v.trim().to_string())
                    });
                    let matches_etag = inm.as_deref() == Some("\"etag-v020\"");
                    seen_cb.lock().expect("lock").push(inm);
                    if matches_etag {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 304 Not Modified\r\nETag: \"etag-v020\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nETag: \"etag-v020\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(&body).await;
                    }
                });
            }
        });

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("http://{addr}/latest")),
            Some("0.1.4"),
            None,
            true,
            None,
        )
        .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        // Pre-seed etag WITHOUT cached_release: must NOT send If-None-Match.
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                etag: Some("\"etag-v020\"".into()),
                cached_release: None,
                ..Default::default()
            })
            .await
            .expect("seed etag without release");

        let status1 = engine
            .check_for_update(true, CancellationToken::new())
            .await
            .expect("first check");
        assert!(
            matches!(status1, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.2.0")
        );
        assert_eq!(seen_if_none_match.lock().expect("lock").as_slice(), &[None]);

        let saved = engine.updater_store().load_async().await;
        assert_eq!(saved.etag.as_deref(), Some("\"etag-v020\""));
        assert!(saved.cached_release.is_some());
        assert!(saved.last_check_ok);
        assert!(saved.last_check_unix.is_some());

        // Second check (forced) WITH both etag + cached_release -> sends If-None-Match and handles 304.
        let status2 = engine
            .check_for_update(true, CancellationToken::new())
            .await
            .expect("second check 304");
        assert!(
            matches!(status2, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.2.0")
        );
        assert_eq!(
            seen_if_none_match.lock().expect("lock").as_slice(),
            &[None, Some("\"etag-v020\"".to_string())]
        );
        srv.abort();
    }

    #[tokio::test]
    async fn throttled_check_returns_cached_status_while_forced_check_hits_endpoint() {
        use crate::CoreEngine;
        use std::sync::atomic::AtomicUsize;

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let release_json = serde_json::to_vec(&serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://example.com/releases/v0.2.0",
            "body": "Notes",
            "draft": false,
            "prerelease": false,
            "published_at": "2026-12-29T00:00:00Z",
            "assets": [
                { "name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe" },
                { "name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256" }
            ]
        }))
        .expect("json");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body_srv = release_json.clone();
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let hits_srv = hits_srv.clone();
                let body = body_srv.clone();
                tokio::spawn(async move {
                    let _ = read_http_head(&mut sock).await;
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(header.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                });
            }
        });

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("http://{addr}/latest")),
            Some("0.1.4"),
            None,
            true,
            None,
        )
        .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        // First non-forced check (no prior timestamp) -> hits network once.
        let s1 = engine
            .check_for_update(false, CancellationToken::new())
            .await
            .expect("initial check");
        assert!(
            matches!(s1, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.2.0")
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Immediate second non-forced check -> throttled, does NOT hit network, returns cached Available.
        let s2 = engine
            .check_for_update(false, CancellationToken::new())
            .await
            .expect("throttled check");
        assert!(
            matches!(s2, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.2.0")
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // Forced check -> bypasses throttle and hits network again.
        let s3 = engine
            .check_for_update(true, CancellationToken::new())
            .await
            .expect("forced check");
        assert!(
            matches!(s3, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.2.0")
        );
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        srv.abort();
    }

    #[tokio::test]
    async fn download_update_verifies_sha256_persists_pending_and_cleans_part_on_mismatch_or_cancel()
     {
        use crate::{CoreEngine, CoreEvent, updater_state::UpdaterCacheState};

        let exe_bytes = b"MZ-rainstaller-0.2.0-payload".repeat(128);
        let expected_sha = sha256_hex(&exe_bytes);
        let good_sha_body = format!("{expected_sha}  Rainstaller.exe\n").into_bytes();
        let bad_sha_body = format!("{}  Rainstaller.exe\n", "0".repeat(64)).into_bytes();

        let (base, srv) = spawn_router(vec![
            ("/Rainstaller.exe", "200 OK", exe_bytes.clone()),
            ("/good.sha256", "200 OK", good_sha_body),
            ("/bad.sha256", "200 OK", bad_sha_body),
        ])
        .await;

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("{base}/latest")),
            Some("0.1.4"),
            None,
            true,
            None,
        )
        .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);
        let mut events = engine.subscribe_events();

        // Pre-seed existing state fields and an older cached exe to verify preservation + pruning.
        let old_cached = engine
            .updater_store()
            .updates_dir()
            .join("Rainstaller-0.1.3.exe");
        fs::create_dir_all(engine.updater_store().updates_dir()).expect("mkdir");
        fs::write(&old_cached, b"old-exe").expect("write old");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                etag: Some("\"etag-keep\"".into()),
                last_check_unix: Some(1_700_000_000),
                last_check_ok: true,
                announced_version: Some("v0.1.9".into()),
                ..Default::default()
            })
            .await
            .expect("seed state");

        // 1. Mismatch must fail, clean .part, emit Failed { retryable_info: Some(..) }, and not persist pending.
        let bad_info = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.2.0".into(),
            has_update: true,
            release_url: "https://example.com/releases/v0.2.0".into(),
            notes: "## Notes".into(),
            exe_url: format!("{base}/Rainstaller.exe"),
            sha256_url: format!("{base}/bad.sha256"),
            published_at: "2026-12-29T00:00:00Z".into(),
        };
        let err = engine
            .download_update(bad_info.clone(), CancellationToken::new())
            .await
            .expect_err("mismatch must fail");
        assert!(
            matches!(err, AppError::Sha256Mismatch { .. }),
            "got {err:?}"
        );
        assert!(
            !engine
                .updater_store()
                .updates_dir()
                .join("Rainstaller-0.2.0.exe.part")
                .exists(),
            ".part must be cleaned on mismatch"
        );
        assert!(
            !engine
                .updater_store()
                .updates_dir()
                .join("Rainstaller-0.2.0.exe")
                .exists(),
            "final exe must not exist on mismatch"
        );
        assert!(engine.updater_store().load_async().await.pending.is_none());

        let mut saw_failed = false;
        while let Ok(ev) = events.try_recv() {
            if let CoreEvent::AppUpdateStatus(AppUpdateStatus::Failed { retryable_info, .. }) = ev {
                assert_eq!(retryable_info, Some(bad_info.clone()));
                saw_failed = true;
            }
        }
        assert!(saw_failed, "must emit Failed with retryable_info");

        // 2. Cancelled token must fail and leave no .part or final exe.
        let good_info = UpdateInfo {
            sha256_url: format!("{base}/good.sha256"),
            ..bad_info
        };
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = engine
            .download_update(good_info.clone(), cancelled)
            .await
            .expect_err("cancelled must fail");
        assert!(matches!(err, AppError::Cancelled));
        assert!(
            !engine
                .updater_store()
                .updates_dir()
                .join("Rainstaller-0.2.0.exe.part")
                .exists(),
            ".part must not exist on cancel"
        );
        while events.try_recv().is_ok() {}

        // 3. Happy path downloads, verifies SHA-256, prunes old exes, persists pending, emits Downloading + Ready.
        let pending = engine
            .download_update(good_info.clone(), CancellationToken::new())
            .await
            .expect("download ok");
        assert_eq!(pending.version, "v0.2.0");
        assert_eq!(pending.sha256, expected_sha);
        assert_eq!(pending.size_bytes, exe_bytes.len() as u64);
        assert_eq!(pending.exe_filename, "Rainstaller-0.2.0.exe");
        assert_eq!(
            pending.published_at.as_deref(),
            Some("2026-12-29T00:00:00Z")
        );
        assert!(engine.updater_store().pending_exe_path(&pending).exists());
        assert!(!old_cached.exists(), "older cached exe must be pruned");

        let saved = engine.updater_store().load_async().await;
        assert_eq!(saved.pending, Some(pending.clone()));
        assert_eq!(saved.etag.as_deref(), Some("\"etag-keep\""));
        assert_eq!(saved.last_check_unix, Some(1_700_000_000));
        assert_eq!(saved.announced_version.as_deref(), Some("v0.1.9"));

        let mut saw_downloading = false;
        let mut saw_ready = false;
        while let Ok(ev) = events.try_recv() {
            match ev {
                CoreEvent::AppUpdateStatus(AppUpdateStatus::Downloading { .. }) => {
                    saw_downloading = true;
                }
                CoreEvent::AppUpdateStatus(AppUpdateStatus::Ready(p)) if p == pending => {
                    saw_ready = true;
                }
                _ => {}
            }
        }
        assert!(saw_downloading, "must emit Downloading status");
        assert!(saw_ready, "must emit Ready status");

        srv.abort();
    }

    #[tokio::test]
    async fn install_pending_update_rejects_tampered_or_missing_cached_exe_without_spawning_swap() {
        use crate::{
            CoreEngine, CoreEvent,
            updater_state::{PendingUpdate, UpdaterCacheState},
        };

        let tmp = TempDir::new().expect("temp dir");
        let target_dir = TempDir::new().expect("target dir");
        let target_exe = target_dir.path().join("Rainstaller.exe");
        fs::write(&target_exe, b"old-exe").expect("write target");

        let launched: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
        let launched_cb = launched.clone();
        let launcher: LaunchFn = Arc::new(move |script| {
            launched_cb.lock().expect("lock").push(script);
            Ok(())
        });

        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater =
            Updater::with_test_config(dl.clone(), None, Some("0.1.4"), None, true, Some(launcher))
                .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);
        let mut events = engine.subscribe_events();

        let good_payload = b"MZ-genuine-0.2.0";
        let cached_release = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.2.0".into(),
            has_update: true,
            release_url: "https://example.com/releases/v0.2.0".into(),
            notes: "Release notes".into(),
            exe_url: "https://example.com/Rainstaller.exe".into(),
            sha256_url: "https://example.com/Rainstaller.exe.sha256".into(),
            published_at: "2026-12-29T00:00:00Z".into(),
        };
        let pending = PendingUpdate {
            version: "v0.2.0".into(),
            sha256: sha256_hex(good_payload),
            size_bytes: good_payload.len() as u64,
            exe_filename: "Rainstaller-0.2.0.exe".into(),
            notes: "Release notes".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
            release_url: "https://example.com/releases/v0.2.0".into(),
        };
        let cached_exe = engine.updater_store().pending_exe_path(&pending);
        fs::create_dir_all(cached_exe.parent().expect("parent")).expect("mkdir");

        // 1. Tampered cached exe -> Check #3 rejects, deletes bad file, clears pending, emits Failed, no stage/swap.
        fs::write(&cached_exe, b"TAMPERED-BYTES").expect("write tampered");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(cached_release.clone()),
                pending: Some(pending.clone()),
                ..Default::default()
            })
            .await
            .expect("save state");

        let err = engine
            .install_pending_update_for_exe(&target_exe)
            .await
            .expect_err("tampered exe must fail");
        assert!(
            matches!(err, AppError::Sha256Mismatch { .. }),
            "got {err:?}"
        );
        assert!(!cached_exe.exists(), "tampered cached exe must be deleted");
        assert!(engine.updater_store().load_async().await.pending.is_none());
        assert!(launched.lock().expect("lock").is_empty());
        assert_eq!(
            fs::read_dir(target_dir.path()).expect("read dir").count(),
            1,
            "no stage dir should be created"
        );
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::AppUpdateStatus(AppUpdateStatus::Failed {
                retryable_info: Some(ref info),
                ..
            })) if info.exe_url == cached_release.exe_url
        ));

        // 2. Missing cached exe -> Check #3 rejects, clears pending, emits Failed, no stage/swap.
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(cached_release.clone()),
                pending: Some(pending.clone()),
                ..Default::default()
            })
            .await
            .expect("save state");

        let err = engine
            .install_pending_update_for_exe(&target_exe)
            .await
            .expect_err("missing exe must fail");
        assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");
        assert!(engine.updater_store().load_async().await.pending.is_none());
        assert!(launched.lock().expect("lock").is_empty());
        assert_eq!(
            fs::read_dir(target_dir.path()).expect("read dir").count(),
            1,
            "no stage dir should be created"
        );
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::AppUpdateStatus(AppUpdateStatus::Failed {
                retryable_info: Some(ref info),
                ..
            })) if info.exe_url == cached_release.exe_url
        ));

        // 3. Valid cached exe -> stages on target dir, writes swap script with --updated, records applied, clears pending, launches.
        fs::write(&cached_exe, good_payload).expect("write good exe");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(cached_release),
                pending: Some(pending.clone()),
                ..Default::default()
            })
            .await
            .expect("save state");

        engine
            .install_pending_update_for_exe(&target_exe)
            .await
            .expect("install ok");
        let scripts = launched.lock().expect("lock").clone();
        assert_eq!(scripts.len(), 1);
        let script_text = fs::read_to_string(&scripts[0]).expect("read script");
        assert!(script_text.contains("--updated"));
        let saved = engine.updater_store().load_async().await;
        assert!(saved.pending.is_none());
        let applied = saved.applied.expect("applied must be recorded");
        assert_eq!(applied.version, "v0.2.0");
        assert_eq!(applied.notes, "Release notes");
    }

    #[test]
    fn stage_verified_copy_stages_on_target_dir_and_verifies_digest() {
        let src_dir = TempDir::new().expect("src dir");
        let dst_dir = TempDir::new().expect("dst dir");
        let src = src_dir.path().join("Rainstaller-0.2.0.exe");
        let dst = dst_dir.path().join("Rainstaller.exe");
        let payload = vec![0x5Au8; 150 * 1024];
        fs::write(&src, &payload).expect("write src");
        let good_sha = sha256_hex(&payload);

        stage_verified_copy(&src, &dst, &good_sha).expect("copy ok");
        assert_eq!(fs::read(&dst).expect("read dst"), payload);

        // Wrong digest must fail and remove dst.
        let dst_bad = dst_dir.path().join("Rainstaller-bad.exe");
        let err =
            stage_verified_copy(&src, &dst_bad, &"f".repeat(64)).expect_err("bad digest must fail");
        assert!(
            matches!(err, AppError::Sha256Mismatch { .. }),
            "got {err:?}"
        );
        assert!(!dst_bad.exists(), "dst must be removed on digest mismatch");
    }

    #[test]
    fn swap_script_forwards_updated_flag_on_relaunch() {
        let script = generate_swap_script(
            9999,
            Path::new(r#"D:\Apps\Rainstaller\Rainstaller.exe"#),
            Path::new(r#"D:\Apps\Rainstaller\.rainstaller-update-9999-0\Rainstaller.exe"#),
            Path::new(r#"D:\Apps\Rainstaller\.rainstaller-update-9999-0"#),
        );
        assert!(
            script.contains(
                r#"start "" /D "D:\Apps\Rainstaller" "D:\Apps\Rainstaller\Rainstaller.exe" --updated"#
            ),
            "script did not pass --updated:\n{script}"
        );
    }

    #[tokio::test]
    async fn take_applied_update_consumes_matching_version_once_and_ignores_mismatch() {
        use crate::{
            CoreEngine,
            updater_state::{AppliedUpdate, UpdaterCacheState},
        };

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(dl.clone(), None, Some("0.1.5"), None, true, None)
            .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        // 1. Missing applied -> None.
        assert_eq!(
            engine.take_applied_update("0.1.5").await.expect("take"),
            None
        );

        // 2. Matching version with v-prefix normalization -> returns Some once, then None.
        let applied = AppliedUpdate {
            version: "v0.1.5".into(),
            notes: "## What's New\n- Everything".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
        };
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                applied: Some(applied.clone()),
                ..Default::default()
            })
            .await
            .expect("save applied");

        assert_eq!(
            engine
                .take_applied_update("0.1.5")
                .await
                .expect("take match"),
            Some(applied)
        );
        assert_eq!(
            engine
                .take_applied_update("0.1.5")
                .await
                .expect("second take must be None"),
            None
        );
        assert!(engine.updater_store().load_async().await.applied.is_none());

        // 3. Mismatched version -> clears applied and returns None.
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                applied: Some(AppliedUpdate {
                    version: "v0.1.9".into(),
                    notes: "Stale".into(),
                    published_at: None,
                }),
                ..Default::default()
            })
            .await
            .expect("save mismatched");

        assert_eq!(
            engine
                .take_applied_update("0.1.5")
                .await
                .expect("take mismatch"),
            None
        );
        assert!(
            engine.updater_store().load_async().await.applied.is_none(),
            "mismatched applied must still be cleared"
        );

        // 4. mark_update_announced + get_updater_announced_version round-trip.
        assert_eq!(engine.get_updater_announced_version().await, None);
        engine
            .mark_update_announced(" v0.2.0 ")
            .await
            .expect("mark announced");
        assert_eq!(
            engine.get_updater_announced_version().await.as_deref(),
            Some("v0.2.0")
        );

        // 5. get_cached_release_notes returns matching version notes and ignores mismatches.
        assert_eq!(engine.get_cached_release_notes("0.1.5").await, None);
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(UpdateInfo {
                    current_version: "0.1.5".into(),
                    latest_version: "v0.1.5".into(),
                    has_update: false,
                    release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.1.5"
                        .into(),
                    notes: "### Features\n- Cached notes".into(),
                    exe_url: String::new(),
                    sha256_url: String::new(),
                    published_at: "2026-12-29T00:00:00Z".into(),
                }),
                ..Default::default()
            })
            .await
            .expect("save cached release");
        assert_eq!(
            engine.get_cached_release_notes("0.1.5").await,
            Some(AppliedUpdate {
                version: "v0.1.5".into(),
                notes: "### Features\n- Cached notes".into(),
                published_at: Some("2026-12-29T00:00:00Z".into()),
            })
        );
        assert_eq!(engine.get_cached_release_notes("0.1.6").await, None);
    }

    #[tokio::test]
    async fn background_check_failure_is_silent_and_preserves_verified_pending() {
        use crate::{
            CoreEngine, CoreEvent,
            updater_state::{PendingUpdate, UpdaterCacheState},
        };

        let (base, srv) = spawn_router(vec![(
            "/latest",
            "500 Internal Server Error",
            b"upstream error".to_vec(),
        )])
        .await;

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl.clone(),
            Some(&format!("{base}/latest")),
            Some("0.1.4"),
            None,
            true,
            None,
        )
        .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        let payload = b"MZ-verified-0.1.5";
        let pending = PendingUpdate {
            version: "v0.1.5".into(),
            sha256: sha256_hex(payload),
            size_bytes: payload.len() as u64,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: "Release 0.1.5".into(),
            published_at: Some("2026-12-28T00:00:00Z".into()),
            release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.1.5".into(),
        };
        let exe_path = engine.updater_store().pending_exe_path(&pending);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, payload).expect("write pending exe");
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                pending: Some(pending.clone()),
                ..Default::default()
            })
            .await
            .expect("seed state");

        let mut events = engine.subscribe_events();
        let err = engine
            .check_for_update(false, CancellationToken::new())
            .await
            .expect_err("500 must fail");
        assert!(matches!(err, AppError::Network(_)), "got {err:?}");

        let mut emitted = Vec::new();
        while let Ok(CoreEvent::AppUpdateStatus(status)) = events.try_recv() {
            emitted.push(status);
        }
        assert!(
            emitted.is_empty(),
            "silent background failure must not emit Checking or Failed: {emitted:?}"
        );

        let saved = engine.updater_store().load_async().await;
        assert!(saved.last_check_unix.is_some());
        assert!(!saved.last_check_ok);
        assert_eq!(saved.pending, Some(pending.clone()));

        // Forced check failure when a verified pending update exists must not emit Failed.
        let err = engine
            .check_for_update(true, CancellationToken::new())
            .await
            .expect_err("forced 500 must fail");
        assert!(matches!(err, AppError::Network(_)), "got {err:?}");
        let mut forced_emitted = Vec::new();
        while let Ok(CoreEvent::AppUpdateStatus(status)) = events.try_recv() {
            forced_emitted.push(status);
        }
        assert!(
            !forced_emitted
                .iter()
                .any(|s| matches!(s, AppUpdateStatus::Failed { .. })),
            "forced failure must not emit Failed over verified Ready: {forced_emitted:?}"
        );
        assert_eq!(
            forced_emitted.last(),
            Some(&AppUpdateStatus::Ready(pending))
        );

        srv.abort();
    }

    #[tokio::test]
    async fn throttled_check_prefers_newer_cached_release_over_older_pending() {
        use crate::{
            CoreEngine,
            updater_state::{PendingUpdate, UpdaterCacheState},
        };

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(
            dl.clone(),
            Some("http://127.0.0.1:1/unreachable"),
            Some("0.1.4"),
            None,
            true,
            None,
        )
        .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        let payload = b"MZ-verified-0.1.5";
        let pending_015 = PendingUpdate {
            version: "v0.1.5".into(),
            sha256: sha256_hex(payload),
            size_bytes: payload.len() as u64,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: "Old pending".into(),
            published_at: Some("2026-12-28T00:00:00Z".into()),
            release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.1.5".into(),
        };
        let exe_path = engine.updater_store().pending_exe_path(&pending_015);
        fs::create_dir_all(exe_path.parent().expect("parent")).expect("mkdir");
        fs::write(&exe_path, payload).expect("write pending exe");

        let cached_016 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.6".into(),
            has_update: true,
            release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.1.6".into(),
            notes: "Newer release".into(),
            exe_url: "https://example.com/Rainstaller-0.1.6.exe".into(),
            sha256_url: "https://example.com/Rainstaller-0.1.6.exe.sha256".into(),
            published_at: "2026-12-29T00:00:00Z".into(),
        };
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_secs() as i64;
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(cached_016),
                last_check_unix: Some(now_unix),
                last_check_ok: true,
                pending: Some(pending_015.clone()),
                ..Default::default()
            })
            .await
            .expect("seed state");

        let status = engine
            .check_for_update(false, CancellationToken::new())
            .await
            .expect("throttled check");
        assert!(
            matches!(status, AppUpdateStatus::Available(ref info) if info.latest_version == "v0.1.6"),
            "expected newer Available(v0.1.6), got {status:?}"
        );

        // When cached_release matches the verified pending version, throttled check returns Ready.
        let cached_015 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.1.5".into(),
            notes: "Old pending".into(),
            exe_url: "https://example.com/Rainstaller-0.1.5.exe".into(),
            sha256_url: "https://example.com/Rainstaller-0.1.5.exe.sha256".into(),
            published_at: "2026-12-28T00:00:00Z".into(),
        };
        engine
            .updater_store()
            .save_async(&UpdaterCacheState {
                cached_release: Some(cached_015),
                last_check_unix: Some(now_unix),
                last_check_ok: true,
                pending: Some(pending_015.clone()),
                ..Default::default()
            })
            .await
            .expect("seed matching state");

        let status = engine
            .check_for_update(false, CancellationToken::new())
            .await
            .expect("throttled matching check");
        assert_eq!(status, AppUpdateStatus::Ready(pending_015));
    }

    #[tokio::test]
    async fn restore_pending_update_prunes_leftover_cached_exes_when_no_pending_exists() {
        use crate::CoreEngine;

        let tmp = TempDir::new().expect("temp dir");
        let dl = Downloader::with_http_allowed_for_tests("Test/1.0").expect("dl");
        let updater = Updater::with_test_config(dl.clone(), None, Some("0.1.5"), None, true, None)
            .expect("updater");
        let engine = CoreEngine::with_test_updater(tmp.path().to_path_buf(), updater, dl);

        let updates_dir = engine.updater_store().updates_dir().to_path_buf();
        fs::create_dir_all(&updates_dir).expect("mkdir");
        let leftover = updates_dir.join("Rainstaller-0.1.5.exe");
        fs::write(&leftover, b"applied-exe").expect("write leftover");

        let status = engine.restore_pending_update().await;
        assert_eq!(status, AppUpdateStatus::Idle);
        assert!(
            !leftover.exists(),
            "leftover cached exe should be pruned when pending is None"
        );
    }
}
