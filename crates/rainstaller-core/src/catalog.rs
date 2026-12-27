//! Catalog schema, validation, and HTTPS client with ETag caching.

use std::{
    collections::{HashMap, HashSet},
    error::Error as StdError,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures_util::StreamExt;
use reqwest::{
    StatusCode,
    header::{ACCEPT, CACHE_CONTROL, ETAG, IF_NONE_MATCH},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{
    config::{USER_AGENT, write_file_atomic},
    error::{AppError, Result, map_io_error},
    state::now_rfc3339,
};

pub const SUPPORTED_CATALOG_SCHEMA_VERSION: u32 = 1;
pub const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_CATALOG_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub schema_version: u32,
    #[serde(default)]
    pub catalog_id: String,
    #[serde(default)]
    pub catalog_name: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub games: Vec<Game>,
    #[serde(default)]
    pub mods: Vec<Mod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub detect: GameDetect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameDetect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_folder_name: Option<String>,
    #[serde(default)]
    pub executable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mod {
    pub id: String,
    pub game_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    pub download: ModDownload,
    pub install: ModInstall,
    #[serde(default)]
    pub unsupported_strategy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModDownload {
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInstall {
    #[serde(rename = "type")]
    pub install_type: String,
    #[serde(default)]
    pub target_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strip_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserve_paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogSource {
    Remote,
    Cache,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchResult {
    pub catalog: Option<Catalog>,
    pub source: CatalogSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMeta {
    pub source: CatalogSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub game_count: usize,
    pub mod_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheEnvelope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fetched_at: Option<String>,
    catalog: Option<Catalog>,
}

#[derive(Debug)]
struct RedirectPolicyError(String);

impl fmt::Display for RedirectPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for RedirectPolicyError {}

fn validation_err(message: impl Into<String>, details: Option<serde_json::Value>) -> AppError {
    AppError::Validation {
        message: message.into(),
        details,
    }
}

fn has_non_empty_authority(trimmed: &str) -> bool {
    let Some((_, rest)) = trimmed.split_once("://") else {
        return false;
    };
    !rest.is_empty() && !rest.starts_with(['/', '\\', '?', '#'])
}

/// Validates that `raw` is a syntactically valid `https://` URL with a non-empty host.
pub fn validate_https_url(raw: &str, label: &str) -> Result<url::Url> {
    let trimmed = raw.trim();
    if !has_non_empty_authority(trimmed) {
        return Err(validation_err(
            format!("{label} must be a valid https:// URL"),
            Some(json!({ "url": raw })),
        ));
    }
    match url::Url::parse(trimmed) {
        Ok(u)
            if u.scheme().eq_ignore_ascii_case("https")
                && u.host_str().is_some_and(|h| !h.is_empty()) =>
        {
            Ok(u)
        }
        _ => Err(validation_err(
            format!("{label} must be a valid https:// URL"),
            Some(json!({ "url": raw })),
        )),
    }
}

fn validate_request_url(raw: &str, label: &str, allow_http: bool) -> Result<url::Url> {
    if !allow_http {
        return validate_https_url(raw, label);
    }
    let trimmed = raw.trim();
    if !has_non_empty_authority(trimmed) {
        return Err(validation_err(
            format!("{label} must be a valid http(s):// URL"),
            Some(json!({ "url": raw })),
        ));
    }
    match url::Url::parse(trimmed) {
        Ok(u)
            if (u.scheme().eq_ignore_ascii_case("https")
                || u.scheme().eq_ignore_ascii_case("http"))
                && u.host_str().is_some_and(|h| !h.is_empty()) =>
        {
            Ok(u)
        }
        _ => Err(validation_err(
            format!("{label} must be a valid http(s):// URL"),
            Some(json!({ "url": raw })),
        )),
    }
}

fn check_redirect_url(
    next: &url::Url,
    previous_count: usize,
    allow_http: bool,
) -> std::result::Result<(), String> {
    let scheme_ok = next.scheme().eq_ignore_ascii_case("https")
        || (allow_http && next.scheme().eq_ignore_ascii_case("http"));
    if !scheme_ok || next.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "Catalog redirect must use https:// (got \"{next}\")"
        ));
    }
    if previous_count >= MAX_REDIRECTS {
        return Err(format!("stopped after {MAX_REDIRECTS} redirects"));
    }
    Ok(())
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(prefix, _)| prefix);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_safe_id_segment(val: &str, label: &str, details: serde_json::Value) -> Result<()> {
    if val == "."
        || val == ".."
        || val.contains(['/', '\\', ':', '\0'])
        || val.ends_with('.')
        || val.ends_with(' ')
        || is_windows_reserved_name(val)
    {
        return Err(validation_err(
            format!("{label} must be a safe single path segment"),
            Some(details),
        ));
    }
    Ok(())
}

/// Validates catalog schema version, IDs, HTTPS URLs, optional SHA-256 digests,
/// dependency references/acyclicity, and flags unknown `install.type` values.
pub fn validate_catalog(catalog: &mut Catalog) -> Result<()> {
    if catalog.schema_version > SUPPORTED_CATALOG_SCHEMA_VERSION {
        return Err(AppError::SchemaUnsupported {
            found: catalog.schema_version,
            supported: SUPPORTED_CATALOG_SCHEMA_VERSION,
            message: "Please update Rainstaller to read this catalog".into(),
        });
    }
    if catalog.schema_version != SUPPORTED_CATALOG_SCHEMA_VERSION {
        return Err(validation_err(
            format!(
                "Unsupported catalog schemaVersion {} (expected {SUPPORTED_CATALOG_SCHEMA_VERSION})",
                catalog.schema_version
            ),
            None,
        ));
    }

    let mut game_ids = HashSet::with_capacity(catalog.games.len());
    for g in &catalog.games {
        if g.id.trim().is_empty() {
            return Err(validation_err("Game entry has an empty id", None));
        }
        validate_safe_id_segment(
            &g.id,
            &format!("Game id {:?}", g.id),
            json!({ "gameId": g.id }),
        )?;
        if !game_ids.insert(g.id.as_str()) {
            return Err(validation_err(
                format!("Duplicate game id {:?}", g.id),
                Some(json!({ "gameId": g.id })),
            ));
        }
    }

    let mut mod_index: HashMap<String, usize> = HashMap::with_capacity(catalog.mods.len());
    for (idx, m) in catalog.mods.iter_mut().enumerate() {
        if m.id.trim().is_empty() {
            return Err(validation_err("Mod entry has an empty id", None));
        }
        validate_safe_id_segment(
            &m.id,
            &format!("Mod id {:?}", m.id),
            json!({ "modId": m.id }),
        )?;
        if mod_index.contains_key(&m.id) {
            return Err(validation_err(
                format!("Duplicate mod id {:?}", m.id),
                Some(json!({ "modId": m.id })),
            ));
        }
        if !game_ids.contains(m.game_id.as_str()) {
            return Err(validation_err(
                format!("Mod {:?} references unknown gameId {:?}", m.id, m.game_id),
                Some(json!({ "modId": m.id, "gameId": m.game_id })),
            ));
        }
        if m.version.trim().is_empty() {
            return Err(validation_err(
                format!("Mod {:?} has an empty version", m.id),
                Some(json!({ "modId": m.id })),
            ));
        }
        validate_safe_id_segment(
            &m.version,
            &format!("Mod {:?} version {:?}", m.id, m.version),
            json!({ "modId": m.id, "version": m.version }),
        )?;
        validate_https_url(&m.download.url, &format!("Mod {:?} download.url", m.id))?;
        if let Some(sha) = m.download.sha256.as_deref()
            && !sha.is_empty()
            && !is_valid_sha256_hex(sha)
        {
            return Err(validation_err(
                format!(
                    "Mod {:?} has invalid download.sha256 (expected 64 hex characters)",
                    m.id
                ),
                Some(json!({ "modId": m.id })),
            ));
        }
        if m.install.install_type.trim().is_empty() {
            return Err(validation_err(
                format!("Mod {:?} has an empty install.type", m.id),
                Some(json!({ "modId": m.id })),
            ));
        }
        m.unsupported_strategy = !matches!(m.install.install_type.as_str(), "file" | "archive");
        mod_index.insert(m.id.clone(), idx);
    }

    for m in &catalog.mods {
        for dep_id in &m.requires {
            if dep_id == &m.id {
                return Err(validation_err(
                    format!("Mod {:?} cannot depend on itself", m.id),
                    Some(json!({ "modId": m.id })),
                ));
            }
            let Some(&dep_idx) = mod_index.get(dep_id) else {
                return Err(validation_err(
                    format!("Mod {:?} requires unknown mod {:?}", m.id, dep_id),
                    Some(json!({ "modId": m.id, "dependencyId": dep_id })),
                ));
            };
            if catalog.mods[dep_idx].game_id != m.game_id {
                return Err(validation_err(
                    format!(
                        "Mod {:?} ({}) cannot depend on cross-game mod {:?} ({})",
                        m.id, m.game_id, dep_id, catalog.mods[dep_idx].game_id
                    ),
                    Some(json!({ "modId": m.id, "dependencyId": dep_id })),
                ));
            }
        }
    }

    // 3-color DFS: 0 = unvisited, 1 = visiting, 2 = visited.
    let mut color = vec![0u8; catalog.mods.len()];
    fn dfs(
        idx: usize,
        mods: &[Mod],
        mod_index: &HashMap<String, usize>,
        color: &mut [u8],
    ) -> Result<()> {
        color[idx] = 1;
        for dep_id in &mods[idx].requires {
            let dep_idx = mod_index[dep_id];
            match color[dep_idx] {
                1 => {
                    return Err(validation_err(
                        format!("Cyclic dependency detected involving {dep_id:?}"),
                        Some(json!({ "modId": mods[idx].id, "dependencyId": dep_id })),
                    ));
                }
                0 => dfs(dep_idx, mods, mod_index, color)?,
                _ => {}
            }
        }
        color[idx] = 2;
        Ok(())
    }

    for idx in 0..catalog.mods.len() {
        if color[idx] == 0 {
            dfs(idx, &catalog.mods, &mod_index, &mut color)?;
        }
    }

    Ok(())
}

fn find_redirect_policy_error(err: &(dyn StdError + 'static)) -> Option<String> {
    let mut cur: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(policy_err) = e.downcast_ref::<RedirectPolicyError>() {
            return Some(policy_err.0.clone());
        }
        cur = e.source();
    }
    None
}

fn meta_from(
    source: CatalogSource,
    url: Option<String>,
    etag: Option<String>,
    fetched_at: Option<String>,
    catalog: Option<&Catalog>,
) -> CatalogMeta {
    CatalogMeta {
        source,
        url,
        etag,
        fetched_at,
        updated_at: catalog.map(|c| c.updated_at.clone()),
        game_count: catalog.map_or(0, |c| c.games.len()),
        mod_count: catalog.map_or(0, |c| c.mods.len()),
    }
}

fn load_cache_entry_sync(path: &Path) -> Result<Option<CacheEnvelope>> {
    let raw = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(map_io_error(err, path)),
    };
    let mut entry: CacheEnvelope = match serde_json::from_slice(&raw) {
        Ok(e) => e,
        Err(_) => return Ok(None),
    };
    let Some(cat) = entry.catalog.as_mut() else {
        return Ok(None);
    };
    if validate_catalog(cat).is_err() {
        return Ok(None);
    }
    Ok(Some(entry))
}

fn save_cache_entry_sync(path: &Path, entry: &CacheEnvelope) -> Result<()> {
    let mut data = serde_json::to_vec_pretty(entry)
        .map_err(|err| AppError::InvalidInput(format!("encode catalog cache: {err}")))?;
    data.push(b'\n');
    write_file_atomic(path, &data)
}

/// Fetches, validates, and atomically caches remote HTTPS catalogs using ETag revalidation.
#[derive(Clone)]
pub struct CatalogClient {
    cache_path: PathBuf,
    client: reqwest::Client,
    cache_lock: Arc<Mutex<()>>,
    meta: Arc<Mutex<Option<CatalogMeta>>>,
    allow_http_for_tests: bool,
}

impl CatalogClient {
    fn build(cache_path: PathBuf, user_agent: &str, allow_http_for_tests: bool) -> Result<Self> {
        let ua = {
            let trimmed = user_agent.trim();
            if trimmed.is_empty() {
                USER_AGENT
            } else {
                trimmed
            }
        };

        let policy = Policy::custom(move |attempt| {
            if let Err(msg) = check_redirect_url(
                attempt.url(),
                attempt.previous().len(),
                allow_http_for_tests,
            ) {
                return attempt.error(RedirectPolicyError(msg));
            }
            attempt.follow()
        });

        let client = reqwest::Client::builder()
            .timeout(DEFAULT_CATALOG_TIMEOUT)
            .user_agent(ua)
            .redirect(policy)
            .build()
            .map_err(|err| AppError::Network(format!("build HTTP client: {err}")))?;

        Ok(Self {
            cache_path,
            client,
            cache_lock: Arc::new(Mutex::new(())),
            meta: Arc::new(Mutex::new(None)),
            allow_http_for_tests,
        })
    }

    pub fn new(cache_path: PathBuf, user_agent: &str) -> Result<Self> {
        Self::build(cache_path, user_agent, false)
    }

    #[cfg(test)]
    pub fn with_http_allowed_for_tests(cache_path: PathBuf, user_agent: &str) -> Result<Self> {
        Self::build(cache_path, user_agent, true)
    }

    async fn load_cache_entry(&self) -> Result<Option<CacheEnvelope>> {
        let guard = self.cache_lock.clone().lock_owned().await;
        let path = self.cache_path.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            load_cache_entry_sync(&path)
        })
        .await?
    }

    async fn save_cache_entry(&self, entry: CacheEnvelope) -> Result<()> {
        let guard = self.cache_lock.clone().lock_owned().await;
        let path = self.cache_path.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            save_cache_entry_sync(&path, &entry)
        })
        .await?
    }

    async fn set_meta(&self, meta: CatalogMeta) {
        let mut slot = self.meta.lock().await;
        *slot = Some(meta);
    }

    async fn offline_result(&self, cached: Option<CacheEnvelope>, reason: String) -> FetchResult {
        if let Some(entry) = cached {
            let meta = meta_from(
                CatalogSource::Cache,
                entry.url.clone(),
                entry.etag.clone(),
                entry.fetched_at.clone(),
                entry.catalog.as_ref(),
            );
            self.set_meta(meta).await;
            FetchResult {
                catalog: entry.catalog,
                source: CatalogSource::Cache,
                etag: entry.etag,
                fetched_at: entry.fetched_at,
                offline_error: Some(reason),
            }
        } else {
            self.set_meta(CatalogMeta {
                source: CatalogSource::None,
                url: None,
                etag: None,
                fetched_at: None,
                updated_at: None,
                game_count: 0,
                mod_count: 0,
            })
            .await;
            FetchResult {
                catalog: None,
                source: CatalogSource::None,
                etag: None,
                fetched_at: None,
                offline_error: Some(reason),
            }
        }
    }

    pub async fn fetch(
        &self,
        raw_url: &str,
        force: bool,
        token: &CancellationToken,
    ) -> Result<FetchResult> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let clean_url =
            validate_request_url(raw_url, "Catalog URL", self.allow_http_for_tests)?.to_string();

        let cached = tokio::select! {
            biased;
            _ = token.cancelled() => return Err(AppError::Cancelled),
            res = self.load_cache_entry() => match res {
                Ok(Some(entry))
                    if entry.url.as_deref().is_none_or(str::is_empty)
                        || entry.url.as_deref() == Some(clean_url.as_str()) =>
                {
                    Some(entry)
                }
                Err(err @ AppError::TaskJoin(_)) => return Err(err),
                _ => None,
            }
        };

        let mut req = self
            .client
            .get(&clean_url)
            .header(ACCEPT, "application/json");
        if force {
            req = req.header(CACHE_CONTROL, "no-cache");
        } else if let Some(etag) = cached
            .as_ref()
            .and_then(|e| e.etag.as_deref())
            .filter(|s| !s.is_empty())
        {
            req = req.header(IF_NONE_MATCH, etag);
        }

        let resp = tokio::select! {
            biased;
            _ = token.cancelled() => return Err(AppError::Cancelled),
            res = req.send() => match res {
                Ok(resp) => resp,
                Err(err) => {
                    if let Some(msg) = find_redirect_policy_error(&err) {
                        return Err(validation_err(msg, None));
                    }
                    return Ok(self.offline_result(cached, err.to_string()).await);
                }
            }
        };

        match resp.status() {
            StatusCode::NOT_MODIFIED => {
                let Some(entry) = cached else {
                    return Err(validation_err(
                        "Catalog server returned 304 without a cached catalog",
                        None,
                    ));
                };
                let resp_etag = resp
                    .headers()
                    .get(ETAG)
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let etag = resp_etag.or_else(|| entry.etag.clone());
                let fetched_at = now_rfc3339();
                if etag != entry.etag {
                    let _ = self
                        .save_cache_entry(CacheEnvelope {
                            url: Some(clean_url.clone()),
                            etag: etag.clone(),
                            fetched_at: Some(fetched_at.clone()),
                            catalog: entry.catalog.clone(),
                        })
                        .await;
                }
                let meta = meta_from(
                    CatalogSource::Remote,
                    Some(clean_url),
                    etag.clone(),
                    Some(fetched_at.clone()),
                    entry.catalog.as_ref(),
                );
                self.set_meta(meta).await;
                Ok(FetchResult {
                    catalog: entry.catalog,
                    source: CatalogSource::Remote,
                    etag,
                    fetched_at: Some(fetched_at),
                    offline_error: None,
                })
            }

            StatusCode::OK => {
                let resp_etag = resp
                    .headers()
                    .get(ETAG)
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if let Some(len) = resp.content_length()
                    && len > MAX_CATALOG_BYTES as u64
                {
                    return Err(validation_err(
                        "Catalog response exceeds 16 MiB size limit",
                        None,
                    ));
                }
                let mut stream = resp.bytes_stream();
                let mut body = Vec::new();
                loop {
                    let next = tokio::select! {
                        biased;
                        _ = token.cancelled() => return Err(AppError::Cancelled),
                        item = stream.next() => item,
                    };
                    match next {
                        Some(Ok(chunk)) => {
                            if body.len().saturating_add(chunk.len()) > MAX_CATALOG_BYTES {
                                return Err(validation_err(
                                    "Catalog response exceeds 16 MiB size limit",
                                    None,
                                ));
                            }
                            body.extend_from_slice(&chunk);
                        }
                        Some(Err(err)) => {
                            return Ok(self.offline_result(cached, err.to_string()).await);
                        }
                        None => break,
                    }
                }

                let mut cat: Catalog = serde_json::from_slice(&body)
                    .map_err(|err| validation_err(format!("Parse catalog JSON: {err}"), None))?;
                validate_catalog(&mut cat)?;

                if token.is_cancelled() {
                    return Err(AppError::Cancelled);
                }

                let fetched_at = now_rfc3339();
                let entry = CacheEnvelope {
                    url: Some(clean_url.clone()),
                    etag: resp_etag,
                    fetched_at: Some(fetched_at.clone()),
                    catalog: Some(cat),
                };
                self.save_cache_entry(entry.clone()).await?;
                let meta = meta_from(
                    CatalogSource::Remote,
                    Some(clean_url),
                    entry.etag.clone(),
                    entry.fetched_at.clone(),
                    entry.catalog.as_ref(),
                );
                self.set_meta(meta).await;
                Ok(FetchResult {
                    catalog: entry.catalog,
                    source: CatalogSource::Remote,
                    etag: entry.etag,
                    fetched_at: entry.fetched_at,
                    offline_error: None,
                })
            }

            status => Ok(self
                .offline_result(
                    cached,
                    format!("HTTP {} from catalog server", status.as_u16()),
                )
                .await),
        }
    }

    pub async fn meta(&self) -> Result<CatalogMeta> {
        if let Some(m) = self.meta.lock().await.clone() {
            return Ok(m);
        }
        match self.load_cache_entry().await? {
            Some(entry) => Ok(meta_from(
                CatalogSource::Cache,
                entry.url,
                entry.etag,
                entry.fetched_at,
                entry.catalog.as_ref(),
            )),
            None => Ok(CatalogMeta {
                source: CatalogSource::None,
                url: None,
                etag: None,
                fetched_at: None,
                updated_at: None,
                game_count: 0,
                mod_count: 0,
            }),
        }
    }

    pub async fn load_cache(&self) -> Result<Option<(Catalog, Option<String>)>> {
        let Some(entry) = self.load_cache_entry().await? else {
            return Ok(None);
        };
        Ok(entry.catalog.map(|cat| (cat, entry.etag)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use tempfile::TempDir;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn sample_game(id: &str) -> Game {
        Game {
            id: id.into(),
            name: format!("Game {id}"),
            detect: GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            },
        }
    }

    fn sample_mod(id: &str, game_id: &str, requires: Vec<&str>) -> Mod {
        Mod {
            id: id.into(),
            game_id: game_id.into(),
            name: format!("Mod {id}"),
            summary: "Summary".into(),
            description: None,
            author: Some("Author".into()),
            version: "1.0.0".into(),
            role: None,
            tags: vec!["qol".into()],
            requires: requires.into_iter().map(String::from).collect(),
            download: ModDownload {
                url: "https://example.com/mod.zip".into(),
                filename: "mod.zip".into(),
                size: Some(123),
                sha256: Some("a".repeat(64)),
            },
            install: ModInstall {
                install_type: "archive".into(),
                target_dir: "BepInEx/plugins".into(),
                target_name: None,
                strip_prefix: None,
                exclude: vec![],
                preserve_paths: vec![],
            },
            unsupported_strategy: false,
        }
    }

    fn sample_catalog() -> Catalog {
        Catalog {
            schema_version: SUPPORTED_CATALOG_SCHEMA_VERSION,
            catalog_id: "main".into(),
            catalog_name: "Main Catalog".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            games: vec![sample_game("ror2")],
            mods: vec![sample_mod("bepinex", "ror2", vec![])],
        }
    }

    #[test]
    fn validate_catalog_accepts_valid_and_flags_unknown_strategy() {
        let mut cat = sample_catalog();
        cat.mods.push(Mod {
            id: "future-mod".into(),
            install: ModInstall {
                install_type: "custom-v2".into(),
                ..cat.mods[0].install.clone()
            },
            requires: vec!["bepinex".into()],
            ..cat.mods[0].clone()
        });
        cat.mods[0].unsupported_strategy = true;

        validate_catalog(&mut cat).expect("valid catalog");
        assert!(!cat.mods[0].unsupported_strategy);
        assert!(cat.mods[1].unsupported_strategy);
    }

    #[test]
    fn validate_catalog_checks_schema_versions() {
        let mut newer = sample_catalog();
        newer.schema_version = 2;
        let err = validate_catalog(&mut newer).expect_err("schema > 1 must fail");
        assert!(matches!(
            err,
            AppError::SchemaUnsupported {
                found: 2,
                supported: 1,
                ..
            }
        ));

        let mut zero = sample_catalog();
        zero.schema_version = 0;
        let err = validate_catalog(&mut zero).expect_err("schema 0 must fail");
        assert!(matches!(err, AppError::Validation { .. }));
    }

    #[test]
    fn validate_catalog_rejects_bad_ids_duplicates_and_reserved_names() {
        for bad_id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a:b",
            "a\0b",
            "bad.",
            "bad ",
            "CON",
            "nul.txt",
            "COM1",
            "lpt9.json",
        ] {
            let mut cat = sample_catalog();
            cat.games[0].id = bad_id.into();
            cat.mods[0].game_id = bad_id.into();
            assert!(
                matches!(validate_catalog(&mut cat), Err(AppError::Validation { .. })),
                "game id {bad_id:?} should fail"
            );

            let mut cat = sample_catalog();
            cat.mods[0].id = bad_id.into();
            assert!(
                matches!(validate_catalog(&mut cat), Err(AppError::Validation { .. })),
                "mod id {bad_id:?} should fail"
            );

            let mut cat = sample_catalog();
            cat.mods[0].version = bad_id.into();
            assert!(
                matches!(validate_catalog(&mut cat), Err(AppError::Validation { .. })),
                "version {bad_id:?} should fail"
            );
        }

        let mut dup_game = sample_catalog();
        dup_game.games.push(sample_game("ror2"));
        assert!(matches!(
            validate_catalog(&mut dup_game),
            Err(AppError::Validation { .. })
        ));

        let mut dup_mod = sample_catalog();
        dup_mod.mods.push(sample_mod("bepinex", "ror2", vec![]));
        assert!(matches!(
            validate_catalog(&mut dup_mod),
            Err(AppError::Validation { .. })
        ));

        let mut unknown_game = sample_catalog();
        unknown_game.mods[0].game_id = "missing".into();
        assert!(matches!(
            validate_catalog(&mut unknown_game),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn validate_catalog_rejects_non_https_url_and_bad_sha256() {
        let mut http_cat = sample_catalog();
        http_cat.mods[0].download.url = "http://example.com/mod.zip".into();
        assert!(matches!(
            validate_catalog(&mut http_cat),
            Err(AppError::Validation { .. })
        ));

        let mut no_host = sample_catalog();
        no_host.mods[0].download.url = "https:///mod.zip".into();
        assert!(matches!(
            validate_catalog(&mut no_host),
            Err(AppError::Validation { .. })
        ));

        let mut bad_sha_len = sample_catalog();
        bad_sha_len.mods[0].download.sha256 = Some("abcd".into());
        assert!(matches!(
            validate_catalog(&mut bad_sha_len),
            Err(AppError::Validation { .. })
        ));

        let mut bad_sha_hex = sample_catalog();
        bad_sha_hex.mods[0].download.sha256 = Some("z".repeat(64));
        assert!(matches!(
            validate_catalog(&mut bad_sha_hex),
            Err(AppError::Validation { .. })
        ));

        let mut empty_type = sample_catalog();
        empty_type.mods[0].install.install_type = "   ".into();
        assert!(matches!(
            validate_catalog(&mut empty_type),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn validate_catalog_rejects_self_cross_game_unknown_and_cyclic_deps() {
        let mut self_dep = sample_catalog();
        self_dep.mods[0].requires = vec!["bepinex".into()];
        assert!(matches!(
            validate_catalog(&mut self_dep),
            Err(AppError::Validation { .. })
        ));

        let mut unknown_dep = sample_catalog();
        unknown_dep.mods[0].requires = vec!["missing".into()];
        assert!(matches!(
            validate_catalog(&mut unknown_dep),
            Err(AppError::Validation { .. })
        ));

        let mut cross_game = sample_catalog();
        cross_game.games.push(sample_game("valheim"));
        cross_game
            .mods
            .push(sample_mod("vmod", "valheim", vec!["bepinex"]));
        assert!(matches!(
            validate_catalog(&mut cross_game),
            Err(AppError::Validation { .. })
        ));

        let mut cycle = sample_catalog();
        cycle.mods = vec![
            sample_mod("a", "ror2", vec!["b"]),
            sample_mod("b", "ror2", vec!["c"]),
            sample_mod("c", "ror2", vec!["a"]),
        ];
        assert!(matches!(
            validate_catalog(&mut cycle),
            Err(AppError::Validation { .. })
        ));
    }

    #[test]
    fn redirect_policy_enforces_https_and_limit() {
        let https = url::Url::parse("https://example.com/next.json").expect("https");
        let http = url::Url::parse("http://example.com/next.json").expect("http");
        let ftp = url::Url::parse("ftp://example.com/next.json").expect("ftp");

        assert!(check_redirect_url(&https, 0, false).is_ok());
        assert!(check_redirect_url(&http, 0, false).is_err());
        assert!(check_redirect_url(&ftp, 0, false).is_err());
        assert!(check_redirect_url(&https, MAX_REDIRECTS, false).is_err());
        assert!(check_redirect_url(&http, 0, true).is_ok());
    }

    #[tokio::test]
    async fn prod_client_rejects_http_urls() {
        let dir = TempDir::new().expect("temp dir");
        let client =
            CatalogClient::new(dir.path().join("catalog-cache.json"), "Test/1.0").expect("client");
        let token = CancellationToken::new();
        let err = client
            .fetch("http://127.0.0.1:9999/catalog.json", false, &token)
            .await
            .expect_err("http must be rejected");
        assert!(matches!(err, AppError::Validation { .. }));
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut req = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let n = socket.read(&mut buf).await.expect("read req");
            if n == 0 {
                break;
            }
            req.extend_from_slice(&buf[..n]);
            if req.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8_lossy(&req).into_owned()
    }

    async fn spawn_server<F, Fut>(handler: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: FnOnce(tokio::net::TcpStream) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            handler(socket).await;
        });
        (format!("http://{addr}/catalog.json"), handle)
    }

    #[tokio::test]
    async fn fetch_200_saves_cache_304_revalidates_and_force_sends_no_cache() {
        let dir = TempDir::new().expect("temp dir");
        let cache_path = dir.path().join("catalog-cache.json");
        let client = CatalogClient::with_http_allowed_for_tests(cache_path.clone(), "Test/1.0")
            .expect("test client");
        let body = serde_json::to_vec(&sample_catalog()).expect("serialize catalog");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let url = format!("http://{addr}/catalog.json");
        let body_clone = body.clone();

        let server = tokio::spawn(async move {
            // Request 1: 200 OK with ETag
            let (mut s1, _) = listener.accept().await.expect("accept 1");
            let req1 = read_http_request(&mut s1).await;
            assert!(!req1.to_ascii_lowercase().contains("if-none-match:"));
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_clone.len()
            );
            s1.write_all(resp1.as_bytes()).await.expect("w1h");
            s1.write_all(&body_clone).await.expect("w1b");

            // Request 2: expects If-None-Match, responds 304
            let (mut s2, _) = listener.accept().await.expect("accept 2");
            let req2 = read_http_request(&mut s2).await;
            assert!(req2.to_ascii_lowercase().contains("if-none-match: \"v1\""));
            let resp2 = "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n";
            s2.write_all(resp2.as_bytes()).await.expect("w2");

            // Request 3: force=true sends Cache-Control: no-cache
            let (mut s3, _) = listener.accept().await.expect("accept 3");
            let req3 = read_http_request(&mut s3).await;
            assert!(
                req3.to_ascii_lowercase()
                    .contains("cache-control: no-cache")
            );
            let resp3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v2\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_clone.len()
            );
            s3.write_all(resp3.as_bytes()).await.expect("w3h");
            s3.write_all(&body_clone).await.expect("w3b");
        });

        let token = CancellationToken::new();
        let r1 = client.fetch(&url, false, &token).await.expect("fetch 1");
        assert_eq!(r1.source, CatalogSource::Remote);
        assert_eq!(r1.etag.as_deref(), Some("\"v1\""));
        assert!(cache_path.exists());

        let (cached_cat, cached_etag) = client
            .load_cache()
            .await
            .expect("load cache")
            .expect("cache present");
        assert_eq!(cached_cat.catalog_id, "main");
        assert_eq!(cached_etag.as_deref(), Some("\"v1\""));

        let r2 = client.fetch(&url, false, &token).await.expect("fetch 2");
        assert_eq!(r2.source, CatalogSource::Remote);
        assert_eq!(r2.etag.as_deref(), Some("\"v1\""));

        let r3 = client.fetch(&url, true, &token).await.expect("fetch 3");
        assert_eq!(r3.source, CatalogSource::Remote);
        assert_eq!(r3.etag.as_deref(), Some("\"v2\""));

        let meta = client.meta().await.expect("meta");
        assert_eq!(meta.source, CatalogSource::Remote);
        assert_eq!(meta.etag.as_deref(), Some("\"v2\""));
        assert_eq!(meta.game_count, 1);
        assert_eq!(meta.mod_count, 1);

        server.await.expect("server join");
    }

    #[tokio::test]
    async fn fetch_rejects_oversized_and_invalid_without_clobbering_cache() {
        let dir = TempDir::new().expect("temp dir");
        let cache_path = dir.path().join("catalog-cache.json");
        let client = CatalogClient::with_http_allowed_for_tests(cache_path.clone(), "Test/1.0")
            .expect("test client");
        let valid_body = serde_json::to_vec(&sample_catalog()).expect("json");
        let token = CancellationToken::new();

        // Seed cache first
        let (seed_url, h0) = spawn_server(move |mut s| async move {
            let _ = read_http_request(&mut s).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nETag: \"seed\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                valid_body.len()
            );
            s.write_all(hdr.as_bytes()).await.expect("h");
            s.write_all(&valid_body).await.expect("b");
        })
        .await;
        client
            .fetch(&seed_url, false, &token)
            .await
            .expect("seed fetch");
        h0.await.expect("h0");
        let before = std::fs::read_to_string(&cache_path).expect("read cache");

        // Oversized response
        let (big_url, h1) = spawn_server(|mut s| async move {
            let _ = read_http_request(&mut s).await;
            let total = MAX_CATALOG_BYTES + 1;
            let hdr =
                format!("HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n");
            s.write_all(hdr.as_bytes()).await.expect("h");
            let chunk = vec![b' '; 64 * 1024];
            let mut written = 0usize;
            while written < total {
                let take = (total - written).min(chunk.len());
                if s.write_all(&chunk[..take]).await.is_err() {
                    break;
                }
                written += take;
            }
        })
        .await;
        let err = client
            .fetch(&big_url, true, &token)
            .await
            .expect_err("oversized must fail");
        assert!(matches!(err, AppError::Validation { .. }));
        h1.await.expect("h1");

        // Invalid JSON
        let (bad_json_url, h2) = spawn_server(|mut s| async move {
            let _ = read_http_request(&mut s).await;
            let body = b"{not-json";
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(hdr.as_bytes()).await.expect("h");
            s.write_all(body).await.expect("b");
        })
        .await;
        let err = client
            .fetch(&bad_json_url, true, &token)
            .await
            .expect_err("bad json must fail");
        assert!(matches!(err, AppError::Validation { .. }));
        h2.await.expect("h2");

        // Schema unsupported
        let (bad_schema_url, h3) = spawn_server(|mut s| async move {
            let _ = read_http_request(&mut s).await;
            let body = br#"{"schemaVersion":9,"games":[],"mods":[]}"#;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(hdr.as_bytes()).await.expect("h");
            s.write_all(body).await.expect("b");
        })
        .await;
        let err = client
            .fetch(&bad_schema_url, true, &token)
            .await
            .expect_err("schema 9 must fail");
        assert!(matches!(err, AppError::SchemaUnsupported { found: 9, .. }));
        h3.await.expect("h3");

        assert_eq!(
            std::fs::read_to_string(&cache_path).expect("read after"),
            before
        );
    }

    #[tokio::test]
    async fn fetch_falls_back_to_cache_on_500_or_returns_none_without_cache() {
        let dir = TempDir::new().expect("temp dir");
        let cache_path = dir.path().join("catalog-cache.json");
        let client =
            CatalogClient::with_http_allowed_for_tests(cache_path, "Test/1.0").expect("client");
        let token = CancellationToken::new();

        // Without cache -> source: None
        let (url_500_a, h1) = spawn_server(|mut s| async move {
            let _ = read_http_request(&mut s).await;
            s.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("w");
        })
        .await;
        let none_res = client
            .fetch(&url_500_a, false, &token)
            .await
            .expect("fallback none");
        assert_eq!(none_res.source, CatalogSource::None);
        assert!(none_res.catalog.is_none());
        assert!(none_res.offline_error.is_some());
        h1.await.expect("h1");

        // Seed cache on same listener port by reusing a listener for 200 then 500
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let url = format!("http://{addr}/catalog.json");
        let body = serde_json::to_vec(&sample_catalog()).expect("json");
        let srv = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.expect("a1");
            let _ = read_http_request(&mut s1).await;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nETag: \"ok\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s1.write_all(hdr.as_bytes()).await.expect("h1");
            s1.write_all(&body).await.expect("b1");

            let (mut s2, _) = listener.accept().await.expect("a2");
            let _ = read_http_request(&mut s2).await;
            s2.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("h2");
        });

        let ok = client.fetch(&url, false, &token).await.expect("ok fetch");
        assert_eq!(ok.source, CatalogSource::Remote);
        let fb = client
            .fetch(&url, false, &token)
            .await
            .expect("fallback cache");
        assert_eq!(fb.source, CatalogSource::Cache);
        assert!(fb.catalog.is_some());
        assert!(fb.offline_error.is_some());
        srv.await.expect("srv");
    }

    #[tokio::test]
    async fn fetch_honors_cancellation() {
        let dir = TempDir::new().expect("temp dir");
        let client = CatalogClient::with_http_allowed_for_tests(
            dir.path().join("catalog-cache.json"),
            "Test/1.0",
        )
        .expect("client");
        let token = CancellationToken::new();
        token.cancel();
        let err = client
            .fetch("http://127.0.0.1:9999/catalog.json", false, &token)
            .await
            .expect_err("cancelled must fail");
        assert!(matches!(err, AppError::Cancelled));
    }
}
