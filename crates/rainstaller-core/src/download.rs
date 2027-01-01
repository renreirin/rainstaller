//! Streaming HTTPS mod downloader with SHA-256 verification and cancellation.

use std::{
    collections::HashMap,
    error::Error as StdError,
    ffi::OsString,
    fmt,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    config::USER_AGENT,
    error::{AppError, Result, map_io_error},
};

pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
pub const CHANNEL_CAPACITY: usize = 8;
const MAX_REDIRECTS: usize = 10;
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Streaming download progress snapshot for a mod artifact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub mod_id: String,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bytes_per_sec: f64,
    pub eta_seconds: f64,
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum RedirectCheckError {
    Validation { message: String, url: String },
    TooManyRedirects,
}

struct ActiveDownload {
    id: u64,
    token: CancellationToken,
}

struct ActiveGuard<'a> {
    active: &'a Mutex<HashMap<String, ActiveDownload>>,
    mod_id: String,
    id: u64,
    token: CancellationToken,
}

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.token.cancel();
        let mut map = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if map
            .get(&self.mod_id)
            .is_some_and(|entry| entry.id == self.id)
        {
            map.remove(&self.mod_id);
        }
    }
}

struct PartGuard {
    path: PathBuf,
    armed: bool,
}

impl PartGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Streams HTTPS mod artifacts to disk via a same-directory `.part` file,
/// verifying SHA-256 and supporting per-mod and token-based cancellation.
#[derive(Clone)]
pub struct Downloader {
    client: reqwest::Client,
    user_agent: String,
    active: Arc<Mutex<HashMap<String, ActiveDownload>>>,
    next_id: Arc<AtomicU64>,
    allow_http_for_tests: bool,
}

impl Downloader {
    /// Constructs a downloader enforcing `https://` on initial URLs and redirects.
    pub fn new(user_agent: &str) -> Result<Self> {
        Self::build(
            user_agent,
            false,
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_READ_TIMEOUT,
        )
    }

    #[cfg(test)]
    pub fn with_http_allowed_for_tests(user_agent: &str) -> Result<Self> {
        Self::build(
            user_agent,
            true,
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_READ_TIMEOUT,
        )
    }

    #[cfg(test)]
    pub fn with_timeouts_for_tests(
        user_agent: &str,
        connect_timeout: Duration,
        read_timeout: Duration,
    ) -> Result<Self> {
        Self::build(user_agent, true, connect_timeout, read_timeout)
    }

    fn build(
        user_agent: &str,
        allow_http_for_tests: bool,
        connect_timeout: Duration,
        read_timeout: Duration,
    ) -> Result<Self> {
        let ua = user_agent.trim();
        let ua = if ua.is_empty() {
            USER_AGENT.to_string()
        } else {
            ua.to_string()
        };

        let client = reqwest::Client::builder()
            .connect_timeout(connect_timeout)
            .read_timeout(read_timeout)
            .redirect(build_redirect_policy(allow_http_for_tests))
            .build()
            .map_err(|err| AppError::Network(format!("build HTTP client: {err}")))?;

        Ok(Self {
            client,
            user_agent: ua,
            active: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(AtomicU64::new(1)),
            allow_http_for_tests,
        })
    }

    /// Aborts the active download for `mod_id`, returning whether one was registered.
    pub fn cancel(&self, mod_id: &str) -> bool {
        let token = {
            let map = self.active.lock().unwrap_or_else(|e| e.into_inner());
            map.get(mod_id).map(|entry| entry.token.clone())
        };
        match token {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// Reports whether any download is currently in flight.
    pub fn has_active(&self) -> bool {
        let map = self.active.lock().unwrap_or_else(|e| e.into_inner());
        !map.is_empty()
    }

    /// Streams `raw_url` to `dest_path` via `<dest_path>.part`, verifies `expected_sha256`
    /// when non-empty, and emits throttled progress updates plus a final 100% update.
    pub async fn download<F>(
        &self,
        mod_id: &str,
        raw_url: &str,
        dest_path: &Path,
        expected_sha256: Option<&str>,
        token: &CancellationToken,
        on_progress: F,
    ) -> Result<(u64, String)>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        self.download_single(
            mod_id,
            raw_url,
            dest_path,
            None,
            expected_sha256,
            token,
            on_progress,
        )
        .await
    }

    /// Downloads from ordered mirror `urls`, enforcing exact `expected_size_bytes` and lowercase
    /// `expected_sha256`. Retries next mirror on remote/network/integrity errors, never on cancel or local I/O.
    #[allow(clippy::too_many_arguments)]
    pub async fn download_mirrors<F>(
        &self,
        mod_id: &str,
        urls: &[String],
        dest_path: &Path,
        expected_size_bytes: u64,
        expected_sha256: &str,
        token: &CancellationToken,
        mut on_progress: F,
    ) -> Result<(u64, String)>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        if urls.is_empty() {
            return Err(AppError::Validation {
                message: format!("download {mod_id:?}: no mirror URLs provided"),
                details: None,
            });
        }
        if expected_size_bytes == 0 {
            return Err(AppError::Validation {
                message: format!("download {mod_id:?}: expected_size_bytes must be > 0"),
                details: None,
            });
        }
        if expected_sha256.len() != 64
            || !expected_sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(AppError::Validation {
                message: format!(
                    "download {mod_id:?}: expected_sha256 must be 64 lowercase hex characters"
                ),
                details: None,
            });
        }

        let part_path = part_path_for(dest_path);
        let mut last_err: Option<AppError> = None;
        for raw_url in urls {
            if token.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            let _ = tokio::fs::remove_file(&part_path).await;
            match self
                .download_single(
                    mod_id,
                    raw_url,
                    dest_path,
                    Some(expected_size_bytes),
                    Some(expected_sha256),
                    token,
                    &mut on_progress,
                )
                .await
            {
                Ok(res) => return Ok(res),
                Err(
                    err @ (AppError::Cancelled
                    | AppError::Io(_)
                    | AppError::GameRunning { .. }
                    | AppError::FileLocked { .. }
                    | AppError::TaskJoin(_)
                    | AppError::InvalidInput(_)),
                ) => return Err(err),
                Err(err) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            AppError::Network(format!("download {mod_id:?}: all mirrors failed"))
        }))
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_single<F>(
        &self,
        mod_id: &str,
        raw_url: &str,
        dest_path: &Path,
        expected_size_bytes: Option<u64>,
        expected_sha256: Option<&str>,
        token: &CancellationToken,
        mut on_progress: F,
    ) -> Result<(u64, String)>
    where
        F: FnMut(DownloadProgress) + Send,
    {
        let clean_url = validate_url(raw_url, self.allow_http_for_tests)?;
        let want_sha = normalize_expected_sha256(mod_id, expected_sha256)?;
        validate_dest_path(dest_path)?;

        let child_token = token.child_token();
        let op_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut map = self.active.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(
                mod_id.to_string(),
                ActiveDownload {
                    id: op_id,
                    token: child_token.clone(),
                },
            );
        }
        let _active_guard = ActiveGuard {
            active: &self.active,
            mod_id: mod_id.to_string(),
            id: op_id,
            token: child_token.clone(),
        };

        if child_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let req = self
            .client
            .get(clean_url)
            .header(reqwest::header::USER_AGENT, &self.user_agent);

        let resp = tokio::select! {
            biased;
            _ = child_token.cancelled() => return Err(AppError::Cancelled),
            res = req.send() => res.map_err(|err| map_reqwest_error(err, mod_id, &child_token))?,
        };

        if resp.status() != reqwest::StatusCode::OK {
            return Err(AppError::Network(format!(
                "download {mod_id:?}: unexpected HTTP {}",
                resp.status().as_u16()
            )));
        }

        let content_length = resp.content_length();
        if let (Some(want), Some(cl)) = (expected_size_bytes, content_length)
            && cl != want
        {
            return Err(AppError::Network(format!(
                "download {mod_id:?}: Content-Length {cl} != expected {want}"
            )));
        }
        let total_bytes = content_length.or(expected_size_bytes).unwrap_or(0);
        let part_path = part_path_for(dest_path);
        let (tx, rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAPACITY);

        let writer_handle = tokio::task::spawn_blocking({
            let mod_id = mod_id.to_string();
            let dest_path = dest_path.to_path_buf();
            let want_sha = want_sha.clone();
            let token_bg = child_token.clone();
            move || {
                write_stream_to_disk(
                    mod_id,
                    dest_path,
                    part_path,
                    expected_size_bytes,
                    want_sha,
                    rx,
                    token_bg,
                )
            }
        });

        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let start = Instant::now();
        let mut last_emit = start;

        loop {
            let next_item = tokio::select! {
                biased;
                _ = child_token.cancelled() => {
                    drop(tx);
                    let _ = writer_handle.await;
                    return Err(AppError::Cancelled);
                }
                item = stream.next() => item,
            };

            let Some(chunk_res) = next_item else {
                break;
            };

            let chunk = match chunk_res {
                Ok(chunk) => chunk,
                Err(err) => {
                    let mapped = map_reqwest_error(err, mod_id, &child_token);
                    child_token.cancel();
                    drop(tx);
                    let _ = writer_handle.await;
                    return Err(mapped);
                }
            };

            if chunk.is_empty() {
                continue;
            }

            downloaded = downloaded.saturating_add(chunk.len() as u64);
            let data = chunk.to_vec();

            let send_res = tokio::select! {
                biased;
                _ = child_token.cancelled() => {
                    drop(tx);
                    let _ = writer_handle.await;
                    return Err(AppError::Cancelled);
                }
                res = tx.send(data) => res,
            };

            if send_res.is_err() {
                drop(tx);
                let writer_res = writer_handle.await?;
                return match writer_res {
                    Err(err) => Err(err),
                    Ok(_) if child_token.is_cancelled() => Err(AppError::Cancelled),
                    Ok(_) => Err(AppError::Io(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "download writer task exited unexpectedly",
                    ))),
                };
            }

            let now = Instant::now();
            if now.duration_since(last_emit) >= PROGRESS_INTERVAL {
                on_progress(build_progress(
                    mod_id,
                    downloaded,
                    total_bytes,
                    now.duration_since(start),
                    false,
                ));
                last_emit = now;
            }
        }

        drop(tx);
        let writer_result = writer_handle.await?;
        let (written, actual_sha) = match writer_result {
            Ok(outcome) if !child_token.is_cancelled() => outcome,
            Ok(_) => return Err(AppError::Cancelled),
            Err(err) => return Err(err),
        };

        on_progress(build_progress(
            mod_id,
            written,
            total_bytes,
            start.elapsed(),
            true,
        ));

        Ok((written, actual_sha))
    }
}

fn write_stream_to_disk(
    mod_id: String,
    dest_path: PathBuf,
    part_path: PathBuf,
    expected_size_bytes: Option<u64>,
    want_sha: Option<String>,
    mut rx: mpsc::Receiver<Vec<u8>>,
    token: CancellationToken,
) -> Result<(u64, String)> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
    }

    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    // Declare guard before opening handle so Windows closes `file` before `remove_file`.
    let mut part_guard = PartGuard::new(part_path.clone());
    let mut file = File::create(&part_path).map_err(|err| map_io_error(err, &part_path))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;

    while let Some(chunk) = rx.blocking_recv() {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        file.write_all(&chunk)
            .map_err(|err| map_io_error(err, &part_path))?;
        hasher.update(&chunk);
        written = written.saturating_add(chunk.len() as u64);
    }

    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    file.sync_all()
        .map_err(|err| map_io_error(err, &part_path))?;
    // Explicitly close handle before rename (required on Windows).
    drop(file);

    if let Some(want) = expected_size_bytes
        && written != want
    {
        return Err(AppError::Network(format!(
            "download {mod_id:?}: size {written} != expected {want}"
        )));
    }

    let actual_sha = hex::encode(hasher.finalize());
    if let Some(expected) = want_sha
        && actual_sha != expected
    {
        return Err(AppError::Sha256Mismatch {
            mod_id,
            expected,
            actual: actual_sha,
        });
    }

    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    fs::rename(&part_path, &dest_path).map_err(|err| map_io_error(err, &dest_path))?;
    part_guard.disarm();

    Ok((written, actual_sha))
}

fn build_progress(
    mod_id: &str,
    written: u64,
    total: u64,
    elapsed: Duration,
    done: bool,
) -> DownloadProgress {
    let elapsed_secs = elapsed.as_secs_f64();
    let speed = if elapsed_secs > 0.0 {
        written as f64 / elapsed_secs
    } else {
        0.0
    };

    if done {
        return DownloadProgress {
            mod_id: mod_id.to_string(),
            bytes_downloaded: written,
            total_bytes: if total > 0 { total } else { written },
            percent: 100.0,
            speed_bytes_per_sec: speed,
            eta_seconds: 0.0,
        };
    }

    let (percent, eta_seconds) = if total > 0 {
        let pct = ((written as f64) * 100.0 / (total as f64)).min(100.0);
        let eta = if speed > 0.0 && written < total {
            (total - written) as f64 / speed
        } else {
            0.0
        };
        (pct, eta)
    } else {
        (0.0, 0.0)
    };

    DownloadProgress {
        mod_id: mod_id.to_string(),
        bytes_downloaded: written,
        total_bytes: total,
        percent,
        speed_bytes_per_sec: speed,
        eta_seconds,
    }
}

fn build_redirect_policy(allow_http: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        match check_redirect(attempt.url(), attempt.previous().len(), allow_http) {
            Ok(()) => attempt.follow(),
            Err(RedirectCheckError::Validation { message, url }) => {
                attempt.error(RedirectValidationError { message, url })
            }
            Err(RedirectCheckError::TooManyRedirects) => {
                attempt.error(format!("stopped after {MAX_REDIRECTS} redirects"))
            }
        }
    })
}

fn check_redirect(
    url: &Url,
    previous_count: usize,
    allow_http: bool,
) -> std::result::Result<(), RedirectCheckError> {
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
        return Err(RedirectCheckError::Validation {
            message: format!("download redirect must use {expected} (got {url:?})"),
            url: url.to_string(),
        });
    }

    if previous_count >= MAX_REDIRECTS {
        return Err(RedirectCheckError::TooManyRedirects);
    }

    Ok(())
}

fn validate_url(raw_url: &str, allow_http: bool) -> Result<Url> {
    let trimmed = raw_url.trim();
    if let Some((_scheme, rest)) = trimmed.split_once("://")
        && rest.starts_with('/')
    {
        return Err(AppError::Validation {
            message: "Download URL must have a non-empty host".into(),
            details: Some(serde_json::json!({ "url": raw_url })),
        });
    }

    let parsed = Url::parse(trimmed).map_err(|_| AppError::Validation {
        message: "Download URL must be a valid https:// URL".into(),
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
            message: if allow_http {
                "Download URL must be a valid http:// or https:// URL".into()
            } else {
                "Download URL must be a valid https:// URL".into()
            },
            details: Some(serde_json::json!({ "url": raw_url })),
        });
    }

    Ok(parsed)
}

fn normalize_expected_sha256(
    mod_id: &str,
    expected_sha256: Option<&str>,
) -> Result<Option<String>> {
    let Some(raw) = expected_sha256 else {
        return Ok(None);
    };
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::Validation {
            message: format!(
                "Invalid expected SHA-256 for {mod_id:?} (expected 64 hex characters)"
            ),
            details: Some(serde_json::json!({ "modId": mod_id })),
        });
    }
    Ok(Some(trimmed))
}

fn validate_dest_path(dest_path: &Path) -> Result<()> {
    if dest_path.as_os_str().is_empty()
        || dest_path.to_str().is_some_and(|s| s.trim().is_empty())
        || dest_path.file_name().is_none()
    {
        return Err(AppError::Validation {
            message: "Download destination path must include a file name".into(),
            details: None,
        });
    }
    Ok(())
}

fn map_reqwest_error(err: reqwest::Error, mod_id: &str, token: &CancellationToken) -> AppError {
    if let Some(redirect_err) = find_redirect_validation_error(&err) {
        return AppError::Validation {
            message: redirect_err.message.clone(),
            details: Some(serde_json::json!({
                "modId": mod_id,
                "url": redirect_err.url,
            })),
        };
    }
    if token.is_cancelled() {
        return AppError::Cancelled;
    }
    AppError::Network(format!("download {mod_id:?}: {err}"))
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

fn part_path_for(dest_path: &Path) -> PathBuf {
    let mut os: OsString = dest_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use tempfile::TempDir;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    async fn read_http_request_head(stream: &mut tokio::net::TcpStream) {
        let mut buf = [0u8; 4096];
        let mut received = Vec::new();
        loop {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            received.extend_from_slice(&buf[..n]);
            if received.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
    }

    async fn spawn_static_server(
        status_line: &'static str,
        body: Vec<u8>,
        extra_headers: &'static str,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            read_http_request_head(&mut socket).await;
            let header = format!(
                "HTTP/1.1 {status_line}\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n",
                body.len()
            );
            let _ = socket.write_all(header.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.flush().await;
        });
        (format!("http://{addr}/artifact.zip"), handle)
    }

    async fn spawn_trickle_server(
        chunk: Vec<u8>,
        chunk_count: usize,
        delay: Duration,
    ) -> (
        String,
        tokio::sync::oneshot::Receiver<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let total = chunk.len() * chunk_count;
        let (first_tx, first_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            read_http_request_head(&mut socket).await;
            let header =
                format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n");
            if socket.write_all(header.as_bytes()).await.is_err() {
                return;
            }
            let _ = first_tx.send(());
            for _ in 0..chunk_count {
                if socket.write_all(&chunk).await.is_err() {
                    return;
                }
                let _ = socket.flush().await;
                tokio::time::sleep(delay).await;
            }
        });
        (format!("http://{addr}/slow.zip"), first_rx, handle)
    }

    #[test]
    fn part_path_preserves_original_filename() {
        assert_eq!(
            part_path_for(Path::new("C:/game/.rainstaller/tmp/op/foo.zip")),
            PathBuf::from("C:/game/.rainstaller/tmp/op/foo.zip.part")
        );
        assert_eq!(
            part_path_for(Path::new("archive.tar.gz")),
            PathBuf::from("archive.tar.gz.part")
        );
    }

    #[tokio::test]
    async fn download_valid_verifies_sha256_emits_final_progress_and_cleans_part() {
        let payload = b"rainstaller test artifact payload".repeat(256);
        let expected = sha256_hex(&payload);
        let upper_expected = expected.to_ascii_uppercase();
        let (url, server) = spawn_static_server("200 OK", payload.clone(), "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("nested").join("mod.zip");
        let part = part_path_for(&dest);
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();
        let mut updates = Vec::new();

        let (written, actual) = dl
            .download("mod-a", &url, &dest, Some(&upper_expected), &token, |p| {
                updates.push(p);
            })
            .await
            .expect("download ok");

        server.await.expect("server join");
        assert_eq!(written, payload.len() as u64);
        assert_eq!(actual, expected);
        assert_eq!(fs::read(&dest).expect("read dest"), payload);
        assert!(!part.exists(), "part file must be removed after commit");
        assert!(!dl.has_active());

        let last = updates.last().expect("final progress event");
        assert_eq!(last.mod_id, "mod-a");
        assert_eq!(last.bytes_downloaded, payload.len() as u64);
        assert_eq!(last.total_bytes, payload.len() as u64);
        assert!((last.percent - 100.0).abs() < f64::EPSILON);
        assert!((last.eta_seconds - 0.0).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn download_sha256_mismatch_returns_error_and_deletes_part() {
        let payload = b"some downloaded bytes".to_vec();
        let wrong_sha = "0".repeat(64);
        let (url, server) = spawn_static_server("200 OK", payload, "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("bad.zip");
        let part = part_path_for(&dest);
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();

        let err = dl
            .download("mod-bad", &url, &dest, Some(&wrong_sha), &token, |_| {})
            .await
            .expect_err("mismatch must fail");

        server.await.expect("server join");
        assert!(
            matches!(err, AppError::Sha256Mismatch { ref mod_id, ref expected, .. }
                if mod_id == "mod-bad" && expected == &wrong_sha),
            "got {err:?}"
        );
        assert!(!dest.exists());
        assert!(!part.exists());
        assert!(!dl.has_active());
    }

    #[tokio::test]
    async fn download_cancel_via_token_mid_stream_cleans_part() {
        let chunk = vec![0xABu8; 4096];
        let (url, started_rx, server) =
            spawn_trickle_server(chunk, 100, Duration::from_millis(25)).await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("cancel-token.zip");
        let part = part_path_for(&dest);
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();
        let cancel_handle = token.clone();

        let task = tokio::spawn({
            let dl = dl.clone();
            let dest = dest.clone();
            async move {
                dl.download("mod-tok", &url, &dest, None, &token, |_| {})
                    .await
            }
        });

        started_rx.await.expect("server sent headers");
        tokio::time::sleep(Duration::from_millis(60)).await;
        cancel_handle.cancel();

        let err = task.await.expect("task join").expect_err("must cancel");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert!(!dest.exists());
        assert!(!part.exists());
        assert!(!dl.has_active());
        server.abort();
    }

    #[tokio::test]
    async fn download_cancel_via_registry_returns_true_and_cleans_part() {
        let chunk = vec![0xCDu8; 4096];
        let (url, started_rx, server) =
            spawn_trickle_server(chunk, 100, Duration::from_millis(25)).await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("cancel-reg.zip");
        let part = part_path_for(&dest);
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        assert!(!dl.cancel("missing"));
        let token = CancellationToken::new();

        let task = tokio::spawn({
            let dl = dl.clone();
            let dest = dest.clone();
            async move {
                dl.download("mod-reg", &url, &dest, None, &token, |_| {})
                    .await
            }
        });

        started_rx.await.expect("server sent headers");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(dl.has_active());
        assert!(dl.cancel("mod-reg"));

        let err = task.await.expect("task join").expect_err("must cancel");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert!(!dest.exists());
        assert!(!part.exists());
        assert!(!dl.has_active());
        server.abort();
    }

    #[tokio::test]
    async fn download_non_200_returns_network_error_without_part() {
        let (url, server) = spawn_static_server("404 Not Found", b"nope".to_vec(), "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("missing.zip");
        let part = part_path_for(&dest);
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();

        let err = dl
            .download("mod-404", &url, &dest, None, &token, |_| {})
            .await
            .expect_err("404 must fail");

        server.await.expect("server join");
        assert!(matches!(err, AppError::Network(_)), "got {err:?}");
        assert!(!dest.exists());
        assert!(!part.exists());
        assert!(!dl.has_active());
    }

    #[tokio::test]
    async fn production_downloader_rejects_http_and_invalid_sha256() {
        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("out.zip");
        let dl = Downloader::new("Rainstaller/0.1.0").expect("downloader");
        let token = CancellationToken::new();

        let err = dl
            .download(
                "mod-http",
                "http://example.com/mod.zip",
                &dest,
                None,
                &token,
                |_| {},
            )
            .await
            .expect_err("http must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

        let err = dl
            .download(
                "mod-nohost",
                "https:///mod.zip",
                &dest,
                None,
                &token,
                |_| {},
            )
            .await
            .expect_err("empty host must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

        let err = dl
            .download("mod-empty", "https://", &dest, None, &token, |_| {})
            .await
            .expect_err("empty host must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

        let err = dl
            .download(
                "mod-sha",
                "https://example.com/mod.zip",
                &dest,
                Some("not-hex"),
                &token,
                |_| {},
            )
            .await
            .expect_err("bad sha256 must fail");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn progress_throttling_emits_intermediate_and_final_updates() {
        let chunk = vec![0x5Au8; 1024];
        let (url, _started_rx, server) =
            spawn_trickle_server(chunk, 8, Duration::from_millis(55)).await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("progress.zip");
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();
        let events = Arc::new(StdMutex::new(Vec::new()));
        let events_cb = events.clone();

        let (written, _) = dl
            .download("mod-prog", &url, &dest, None, &token, move |p| {
                events_cb.lock().expect("lock").push(p);
            })
            .await
            .expect("download ok");

        server.await.expect("server join");
        let captured = events.lock().expect("lock").clone();
        assert_eq!(written, 8 * 1024);
        assert!(
            captured.len() >= 3,
            "expected intermediate + final progress updates, got {}",
            captured.len()
        );
        assert!(
            captured[..captured.len() - 1]
                .iter()
                .any(|p| p.percent < 100.0)
        );
        let final_event = captured.last().expect("final event");
        assert!((final_event.percent - 100.0).abs() < f64::EPSILON);
        assert!((final_event.eta_seconds - 0.0).abs() < f64::EPSILON);
        assert_eq!(final_event.bytes_downloaded, written);
        assert_eq!(final_event.total_bytes, written);
    }

    #[tokio::test]
    async fn redirect_policy_rejects_https_to_http_downgrade() {
        let https_url = Url::parse("https://cdn.example.com/mod.zip").expect("parse");
        assert!(check_redirect(&https_url, 1, false).is_ok());

        let http_url = Url::parse("http://cdn.example.com/mod.zip").expect("parse");
        assert!(matches!(
            check_redirect(&http_url, 1, false),
            Err(RedirectCheckError::Validation { .. })
        ));

        let no_host = Url::parse("file:///mod.zip").expect("parse");
        assert!(matches!(
            check_redirect(&no_host, 1, false),
            Err(RedirectCheckError::Validation { .. })
        ));
        assert!(matches!(
            check_redirect(&no_host, 1, true),
            Err(RedirectCheckError::Validation { .. })
        ));

        assert_eq!(
            check_redirect(&https_url, MAX_REDIRECTS, false),
            Err(RedirectCheckError::TooManyRedirects)
        );

        let (redirect_url, server) = spawn_static_server(
            "302 Found",
            Vec::new(),
            "Location: ftp://127.0.0.1/downgraded.zip\r\n",
        )
        .await;
        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("redirect.zip");
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("downloader");
        let token = CancellationToken::new();

        let err = dl
            .download("mod-redir", &redirect_url, &dest, None, &token, |_| {})
            .await
            .expect_err("disallowed redirect scheme must fail");
        server.await.expect("server join");
        assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());
    }

    #[test]
    fn active_guard_does_not_clobber_newer_entry_for_same_mod_id() {
        let active = Mutex::new(HashMap::new());
        let token1 = CancellationToken::new();
        let token2 = CancellationToken::new();

        active.lock().expect("lock").insert(
            "mod-x".to_string(),
            ActiveDownload {
                id: 1,
                token: token1.clone(),
            },
        );
        let guard1 = ActiveGuard {
            active: &active,
            mod_id: "mod-x".to_string(),
            id: 1,
            token: token1,
        };

        active.lock().expect("lock").insert(
            "mod-x".to_string(),
            ActiveDownload {
                id: 2,
                token: token2.clone(),
            },
        );
        drop(guard1);

        let map = active.lock().expect("lock");
        assert_eq!(map.get("mod-x").map(|e| e.id), Some(2));
        assert!(!token2.is_cancelled());
    }

    #[tokio::test]
    async fn download_mirrors_falls_back_on_http_size_and_sha_errors() {
        let payload = b"good mirror payload bytes".to_vec();
        let good_sha = sha256_hex(&payload);
        let good_size = payload.len() as u64;

        let (u404, s404) = spawn_static_server("404 Not Found", b"nope".to_vec(), "").await;
        let (u_bad_cl, s_bad_cl) = spawn_static_server("200 OK", b"short".to_vec(), "").await;
        let (u_bad_sha, s_bad_sha) =
            spawn_static_server("200 OK", vec![b'x'; payload.len()], "").await;
        let (u_ok, s_ok) = spawn_static_server("200 OK", payload.clone(), "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("mirror.zip");
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("dl");
        let (bytes, sha) = dl
            .download_mirrors(
                "m",
                &[u404, u_bad_cl, u_bad_sha, u_ok],
                &dest,
                good_size,
                &good_sha,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("mirror fallback succeeds");
        for srv in [s404, s_bad_cl, s_bad_sha, s_ok] {
            srv.await.expect("join");
        }
        assert_eq!(bytes, good_size);
        assert_eq!(sha, good_sha);
        assert_eq!(fs::read(&dest).expect("read"), payload);
        assert!(!part_path_for(&dest).exists());
    }

    #[tokio::test]
    async fn download_mirrors_does_not_fallback_on_cancel() {
        let chunk = vec![0xAAu8; 4096];
        let (u1, started_rx, s1) = spawn_trickle_server(chunk, 50, Duration::from_millis(20)).await;
        let (u2, _s2) = spawn_static_server("200 OK", b"unused".to_vec(), "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("cancel.zip");
        let dl = Downloader::with_http_allowed_for_tests("TestAgent/1.0").expect("dl");
        let token = CancellationToken::new();
        let cancel_tok = token.clone();
        let sha = "a".repeat(64);
        let task = tokio::spawn(async move {
            dl.download_mirrors("m", &[u1, u2], &dest, 204800, &sha, &token, |_| {})
                .await
        });
        started_rx.await.expect("started");
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_tok.cancel();
        let err = task.await.expect("join").expect_err("must cancel");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        s1.abort();
    }

    async fn spawn_stalled_body_server(
        partial_body: Vec<u8>,
        total_len: usize,
    ) -> (
        String,
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let (sent_tx, sent_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            read_http_request_head(&mut socket).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
            );
            if socket.write_all(header.as_bytes()).await.is_err() {
                return;
            }
            if !partial_body.is_empty() && socket.write_all(&partial_body).await.is_err() {
                return;
            }
            let _ = socket.flush().await;
            let _ = sent_tx.send(());
            let _ = release_rx.await;
        });
        (
            format!("http://{addr}/stalled.zip"),
            sent_rx,
            release_tx,
            handle,
        )
    }

    #[tokio::test]
    async fn download_mirrors_fails_over_on_read_timeout_and_cleans_part() {
        let payload = b"good mirror payload after read timeout".to_vec();
        let good_sha = sha256_hex(&payload);
        let good_size = payload.len() as u64;

        let (u_stall, _sent_rx, release_tx, s_stall) =
            spawn_stalled_body_server(payload[..4].to_vec(), payload.len()).await;
        let (u_ok, s_ok) = spawn_static_server("200 OK", payload.clone(), "").await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("failover.zip");
        let dl = Downloader::with_timeouts_for_tests(
            "TestAgent/1.0",
            Duration::from_millis(150),
            Duration::from_millis(150),
        )
        .expect("dl");
        let (bytes, sha) = dl
            .download_mirrors(
                "m-stall",
                &[u_stall, u_ok],
                &dest,
                good_size,
                &good_sha,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect("must fail over to second mirror");
        let _ = release_tx.send(());
        let _ = s_stall.await;
        s_ok.await.expect("join");
        assert_eq!(bytes, good_size);
        assert_eq!(sha, good_sha);
        assert_eq!(fs::read(&dest).expect("read"), payload);
        assert!(!part_path_for(&dest).exists());
    }

    #[tokio::test]
    async fn download_single_read_timeout_aborts_writer_and_removes_part() {
        let (u_stall, _sent_rx, release_tx, s_stall) =
            spawn_stalled_body_server(b"partial".to_vec(), 1024).await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("unverified.zip");
        let dl = Downloader::with_timeouts_for_tests(
            "TestAgent/1.0",
            Duration::from_millis(150),
            Duration::from_millis(150),
        )
        .expect("dl");
        let err = dl
            .download(
                "m-unverified",
                &u_stall,
                &dest,
                None,
                &CancellationToken::new(),
                |_| {},
            )
            .await
            .expect_err("stalled unverified download must fail");
        let _ = release_tx.send(());
        let _ = s_stall.await;
        assert!(matches!(err, AppError::Network(_)), "got {err:?}");
        assert!(!dest.exists(), "truncated .part must never rename to dest");
        assert!(
            !part_path_for(&dest).exists(),
            ".part must be removed after file handle closes"
        );
    }

    #[tokio::test]
    async fn download_cancel_early_closes_file_before_part_guard_cleanup() {
        let (u_stall, sent_rx, release_tx, s_stall) =
            spawn_stalled_body_server(vec![0x5Au8; 4096], 65536).await;

        let dir = TempDir::new().expect("temp dir");
        let dest = dir.path().join("early-cancel.zip");
        let dl = Downloader::with_timeouts_for_tests(
            "TestAgent/1.0",
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .expect("dl");
        let token = CancellationToken::new();
        let cancel_tok = token.clone();
        let dest_for_task = dest.clone();
        let task = tokio::spawn(async move {
            dl.download("m-early", &u_stall, &dest_for_task, None, &token, |_| {})
                .await
        });
        sent_rx.await.expect("first partial chunk sent");
        // Let the writer create and write the initial chunk before cancelling.
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel_tok.cancel();
        let err = task.await.expect("join").expect_err("must cancel");
        let _ = release_tx.send(());
        let _ = s_stall.await;
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert!(!dest.exists());
        assert!(
            !part_path_for(&dest).exists(),
            ".part must be removed cleanly on Windows"
        );
    }
}
