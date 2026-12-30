//! Safe archive and file extraction into caller-provided staging directories.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use zip::ZipArchive;

use crate::error::{AppError, Result};

pub const DEFAULT_MAX_FILES: usize = 5_000;
pub const DEFAULT_MAX_FILE_SIZE: u64 = 512 * 1024 * 1024;
pub const DEFAULT_MAX_TOTAL_SIZE: u64 = 2 * 1024 * 1024 * 1024;
pub const BUILT_IN_PRESERVE_GLOB: &str = "BepInEx/config/**";
pub const DEFAULT_ROOT_METADATA: &[&str] = &[
    "manifest.json",
    "icon.png",
    "readme.md",
    "changelog.md",
    "license",
    "license.md",
    "license.txt",
];

const COPY_BUF_SIZE: usize = 64 * 1024;

/// Extraction filtering and destination placement options.
#[derive(Debug, Clone, Default)]
pub struct ExtractOptions {
    pub target_dir: String,
    pub target_name: Option<String>,
    pub archive_root: Option<String>,
    pub strip_components: u8,
    pub exclude: Vec<String>,
    pub preserve_paths: Vec<String>,
}

/// Resource bounds enforced on actual read/decompressed bytes during staging.
#[derive(Debug, Clone, Copy)]
pub struct ExtractLimits {
    pub max_files: usize,
    pub max_file_size: u64,
    pub max_total_size: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self {
            max_files: DEFAULT_MAX_FILES,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_total_size: DEFAULT_MAX_TOTAL_SIZE,
        }
    }
}

impl ExtractLimits {
    /// Replaces any zero limit with its default constant.
    pub fn normalized(self) -> Self {
        Self {
            max_files: if self.max_files == 0 {
                DEFAULT_MAX_FILES
            } else {
                self.max_files
            },
            max_file_size: if self.max_file_size == 0 {
                DEFAULT_MAX_FILE_SIZE
            } else {
                self.max_file_size
            },
            max_total_size: if self.max_total_size == 0 {
                DEFAULT_MAX_TOTAL_SIZE
            } else {
                self.max_total_size
            },
        }
    }
}

/// Metadata describing one file written into a staging directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedFile {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
    pub preserve: bool,
}

/// Normalizes a relative path to forward slashes and rejects unsafe segments.
pub fn normalize_rel_path(p: &str) -> Result<String> {
    if p.trim().is_empty() {
        return Err(unsafe_entry(p, "path must not be empty"));
    }
    if p.contains('\0') {
        return Err(unsafe_entry(p, "path contains NUL byte"));
    }

    let norm = p.replace('\\', "/");
    if norm.starts_with('/') {
        return Err(unsafe_entry(p, "absolute path is not allowed"));
    }
    let bytes = norm.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(unsafe_entry(p, "drive-letter path is not allowed"));
    }
    if norm.contains(':') {
        return Err(unsafe_entry(p, "path contains forbidden ':' character"));
    }

    for seg in norm.split('/') {
        if seg.is_empty() {
            return Err(unsafe_entry(p, "path contains an empty segment"));
        }
        if seg == "." || seg == ".." {
            return Err(unsafe_entry(
                p,
                format!("path contains forbidden segment {seg:?}"),
            ));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(unsafe_entry(
                p,
                format!("path contains segment {seg:?} with trailing dot or space"),
            ));
        }
        if is_windows_reserved_name(seg) {
            return Err(unsafe_entry(
                p,
                format!("path contains reserved Windows device name {seg:?}"),
            ));
        }
    }

    Ok(norm)
}

/// Case-insensitive glob matcher supporting `*` within a segment and `**` across segments.
pub fn match_glob(pattern: &str, rel_path: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix("/**")
        && !prefix.is_empty()
        && !prefix.ends_with('/')
        && prefix.is_ascii()
        && rel_path.is_ascii()
        && !prefix.contains(['*', '\\'])
        && !rel_path.contains('\\')
    {
        return rel_path.len() >= prefix.len()
            && rel_path.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
            && (rel_path.len() == prefix.len() || rel_path.as_bytes()[prefix.len()] == b'/');
    }

    let pat = pattern.replace('\\', "/").to_lowercase();
    let rel = rel_path.replace('\\', "/").to_lowercase();
    if pat.is_empty() || rel.is_empty() {
        return false;
    }

    let pat_segs: Vec<&str> = pat.split('/').collect();
    let path_segs: Vec<&str> = rel.split('/').collect();
    let m = pat_segs.len();
    let n = path_segs.len();

    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if pat_segs[i - 1] == "**" {
            dp[i][0] = dp[i - 1][0];
        }
    }

    for i in 1..=m {
        let p_seg = pat_segs[i - 1];
        for j in 1..=n {
            if p_seg == "**" {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if dp[i - 1][j - 1]
                && match_segment(p_seg.as_bytes(), path_segs[j - 1].as_bytes())
            {
                dp[i][j] = true;
            }
        }
    }

    dp[m][n]
}

/// Returns `true` if `rel_path` matches the built-in preserve glob or any caller pattern.
pub fn should_preserve(rel_path: &str, preserve_paths: &[String]) -> bool {
    if match_glob(BUILT_IN_PRESERVE_GLOB, rel_path) {
        return true;
    }
    preserve_paths.iter().any(|pat| match_glob(pat, rel_path))
}

/// Returns `true` if `rel_path` matches any exclusion pattern.
pub fn should_exclude(rel_path: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|pat| match_glob(pat, rel_path))
}

/// Safely copies a single regular file into `dest_dir` while computing SHA-256 and enforcing limits.
pub async fn stage_file(
    src_file: PathBuf,
    dest_dir: PathBuf,
    options: ExtractOptions,
    default_filename: Option<String>,
    limits: ExtractLimits,
    token: &CancellationToken,
) -> Result<Vec<StagedFile>> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let token_bg = token.clone();
    let mut handle = tokio::task::spawn_blocking(move || -> Result<Vec<StagedFile>> {
        if token_bg.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let meta = fs::symlink_metadata(&src_file)?;
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(unsafe_entry(
                src_file.to_string_lossy().as_ref(),
                "source file must not be a symlink",
            ));
        }
        if !file_type.is_file() {
            return Err(unsafe_entry(
                src_file.to_string_lossy().as_ref(),
                "source file must be a regular file",
            ));
        }

        let raw_name = options
            .target_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                default_filename
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| src_file.file_name().and_then(|s| s.to_str()))
            .ok_or_else(|| {
                unsafe_entry(
                    src_file.to_string_lossy().as_ref(),
                    "could not determine valid destination filename",
                )
            })?;

        let norm_name = normalize_rel_path(raw_name)?;
        let target_dir = normalize_optional_dir(&options.target_dir)?;
        let combined = match target_dir {
            Some(dir) => format!("{dir}/{norm_name}"),
            None => norm_name,
        };
        let rel_path = normalize_rel_path(&combined)?;

        let limits = limits.normalized();
        let mut src = File::open(&src_file)?;
        let (size, sha256) = write_staged_file(
            &mut src,
            &dest_dir,
            &rel_path,
            limits.max_file_size,
            limits.max_total_size,
            0,
            &token_bg,
            false,
        )?;

        Ok(vec![StagedFile {
            preserve: should_preserve(&rel_path, &options.preserve_paths),
            rel_path,
            sha256,
            size,
        }])
    });

    tokio::select! {
        biased;
        _ = token.cancelled() => {
            let _ = handle.await;
            Err(AppError::Cancelled)
        }
        res = &mut handle => res?,
    }
}

/// Safely extracts a zip archive into `dest_dir` with traversal, symlink, collision, and bomb guards.
pub async fn stage_archive(
    zip_path: PathBuf,
    dest_dir: PathBuf,
    options: ExtractOptions,
    limits: ExtractLimits,
    token: &CancellationToken,
) -> Result<Vec<StagedFile>> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let token_bg = token.clone();
    let mut handle = tokio::task::spawn_blocking(move || -> Result<Vec<StagedFile>> {
        if token_bg.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let archive_root = match options.archive_root.as_deref() {
            Some(p) => {
                let norm = normalize_optional_dir(p)?;
                if norm.is_none() {
                    return Err(AppError::Archive(
                        "archiveRoot must not be empty or '.'".into(),
                    ));
                }
                norm
            }
            None => None,
        };
        let strip_components = options.strip_components as usize;
        let target_dir = normalize_optional_dir(&options.target_dir)?;
        let limits = limits.normalized();

        let file = BufReader::new(File::open(&zip_path)?);
        let mut archive = ZipArchive::new(file)
            .map_err(|err| AppError::Archive(format!("open archive failed: {err}")))?;

        let mut staged: Vec<StagedFile> = Vec::new();
        let mut seen_files: HashSet<String> = HashSet::new();
        let mut seen_dirs: HashSet<String> = HashSet::new();
        let mut total_bytes: u64 = 0;

        let max_entries = limits.max_files.saturating_mul(10).max(50_000);
        if archive.len() > max_entries {
            return Err(AppError::Archive(format!(
                "archive contains too many entries ({}, max {max_entries})",
                archive.len()
            )));
        }

        for i in 0..archive.len() {
            if token_bg.is_cancelled() {
                return Err(AppError::Cancelled);
            }

            let mut entry = archive
                .by_index(i)
                .map_err(|err| AppError::Archive(format!("read archive entry {i}: {err}")))?;
            let raw_name = entry.name().to_string();

            if entry.is_symlink() {
                return Err(unsafe_entry(
                    &raw_name,
                    "archive contains forbidden symlink entry",
                ));
            }
            if let Some(mode) = entry.unix_mode() {
                let file_type = mode & 0o170000;
                if file_type == 0o120000 {
                    return Err(unsafe_entry(
                        &raw_name,
                        "archive contains forbidden symlink entry",
                    ));
                }
                if file_type != 0 && file_type != 0o100000 && file_type != 0o040000 {
                    return Err(unsafe_entry(
                        &raw_name,
                        format!("archive contains non-regular entry (mode {mode:#o})"),
                    ));
                }
            }

            if raw_name.contains('\0') {
                return Err(unsafe_entry(&raw_name, "path contains NUL byte"));
            }
            let raw_slash = raw_name.replace('\\', "/");
            if raw_slash.starts_with('/') {
                return Err(unsafe_entry(&raw_name, "absolute path is not allowed"));
            }

            let is_dir = entry.is_dir() || raw_slash.ends_with('/');
            if is_dir {
                let trimmed = raw_slash.strip_suffix('/').unwrap_or(&raw_slash);
                if trimmed.is_empty() || trimmed == "." {
                    continue;
                }
                normalize_rel_path(trimmed)?;
                if entry.enclosed_name().is_none() {
                    return Err(unsafe_entry(&raw_name, "entry escapes destination root"));
                }
                continue;
            }

            // Validate raw entry path BEFORE strip_prefix filtering.
            let mut entry_path = normalize_rel_path(&raw_name)?;
            if entry.enclosed_name().is_none() {
                return Err(unsafe_entry(&raw_name, "entry escapes destination root"));
            }

            // Apply archive_root in filter mode.
            if let Some(prefix) = &archive_root {
                match strip_dir_prefix(&entry_path, prefix) {
                    Some(stripped) => entry_path = stripped,
                    None => continue,
                }
            }

            // Strip N leading path segments after archive_root.
            if strip_components > 0 {
                let segs: Vec<&str> = entry_path.split('/').collect();
                if segs.len() <= strip_components {
                    continue;
                }
                entry_path = segs[strip_components..].join("/");
            }

            // Skip root-level metadata only (post-strip).
            if !entry_path.contains('/')
                && DEFAULT_ROOT_METADATA
                    .iter()
                    .any(|meta| entry_path.eq_ignore_ascii_case(meta))
            {
                continue;
            }

            let rel_path = match &target_dir {
                Some(dir) => normalize_rel_path(&format!("{dir}/{entry_path}"))?,
                None => entry_path.clone(),
            };

            if should_exclude(&entry_path, &options.exclude)
                || (rel_path != entry_path && should_exclude(&rel_path, &options.exclude))
            {
                continue;
            }

            let key = rel_path.to_lowercase();
            if seen_files.contains(&key) {
                return Err(unsafe_entry(
                    &rel_path,
                    "archive contains duplicate case-insensitive path",
                ));
            }
            if seen_dirs.contains(&key) {
                return Err(unsafe_entry(
                    &rel_path,
                    "file path collides with existing directory path",
                ));
            }
            for ancestor in ancestor_dirs(&key) {
                if seen_files.contains(ancestor) {
                    return Err(unsafe_entry(
                        &rel_path,
                        "path collides with existing file path",
                    ));
                }
            }

            if staged.len() + 1 > limits.max_files {
                return Err(AppError::Archive(format!(
                    "archive exceeds maximum file count ({})",
                    limits.max_files
                )));
            }

            let (size, sha256) = write_staged_file(
                &mut entry,
                &dest_dir,
                &rel_path,
                limits.max_file_size,
                limits.max_total_size,
                total_bytes,
                &token_bg,
                true,
            )?;

            for ancestor in ancestor_dirs(&key) {
                seen_dirs.insert(ancestor.to_string());
            }
            seen_files.insert(key);
            total_bytes = total_bytes.saturating_add(size);

            staged.push(StagedFile {
                preserve: should_preserve(&rel_path, &options.preserve_paths),
                rel_path,
                sha256,
                size,
            });
        }

        if staged.is_empty() {
            if archive_root.is_some() || strip_components > 0 {
                return Err(AppError::Archive(format!(
                    "archive yielded no files after archiveRoot={archive_root:?}, stripComponents={strip_components}"
                )));
            }
            return Err(AppError::Archive(
                "archive yielded no files to stage".into(),
            ));
        }

        staged.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(staged)
    });

    tokio::select! {
        biased;
        _ = token.cancelled() => {
            let _ = handle.await;
            Err(AppError::Cancelled)
        }
        res = &mut handle => res?,
    }
}

fn unsafe_entry(entry: &str, reason: impl Into<String>) -> AppError {
    AppError::UnsafeEntry {
        entry: entry.to_string(),
        reason: reason.into(),
    }
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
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

fn match_segment(pat: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx: usize = 0;

    while si < s.len() {
        if pi < pat.len() && pat[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = si;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            si = match_idx;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

fn normalize_optional_dir(p: &str) -> Result<Option<String>> {
    let trimmed = p.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Ok(None);
    }
    let trimmed = trimmed.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Err(unsafe_entry(p, "absolute path is not allowed"));
    }
    if trimmed == "." {
        return Ok(None);
    }
    normalize_rel_path(trimmed).map(Some)
}

fn strip_dir_prefix(entry_path: &str, prefix: &str) -> Option<String> {
    let mut entry_segs = entry_path.split('/');
    for p_seg in prefix.split('/') {
        let e_seg = entry_segs.next()?;
        if e_seg.to_lowercase() != p_seg.to_lowercase() {
            return None;
        }
    }
    let rest: Vec<&str> = entry_segs.collect();
    if rest.is_empty() {
        None
    } else {
        Some(rest.join("/"))
    }
}

fn ancestor_dirs(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(idx, _)| &path[..idx])
}

fn join_dest_path(dest_dir: &Path, rel_path: &str) -> PathBuf {
    let mut dst = dest_dir.to_path_buf();
    for seg in rel_path.split('/') {
        dst.push(seg);
    }
    dst
}

#[allow(clippy::too_many_arguments)]
fn write_staged_file<R: Read>(
    reader: &mut R,
    dest_dir: &Path,
    rel_path: &str,
    max_file_size: u64,
    max_total_size: u64,
    current_total: u64,
    token: &CancellationToken,
    is_archive: bool,
) -> Result<(u64, String)> {
    if token.is_cancelled() {
        return Err(AppError::Cancelled);
    }

    let remaining = max_total_size.saturating_sub(current_total);
    let max_read = max_file_size.min(remaining);

    let dst_path = join_dest_path(dest_dir, rel_path);
    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut out = File::create(&dst_path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; COPY_BUF_SIZE];
    let mut written: u64 = 0;

    let copy_res = loop {
        if token.is_cancelled() {
            break Err(AppError::Cancelled);
        }

        let read_res = reader.read(&mut buf);
        let n = match read_res {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(err) if is_archive && is_archive_read_error(&err) => {
                break Err(AppError::Archive(format!(
                    "invalid archive entry {rel_path:?}: {err}"
                )));
            }
            Err(err) => break Err(AppError::Io(err)),
        };

        let next = written.saturating_add(n as u64);
        if next > max_read {
            let msg = if next > max_file_size {
                format!("file {rel_path:?} exceeds maximum file size ({max_file_size} bytes)")
            } else {
                format!("archive exceeds maximum total size ({max_total_size} bytes)")
            };
            break Err(if is_archive {
                AppError::Archive(msg)
            } else {
                AppError::Validation {
                    message: msg,
                    details: None,
                }
            });
        }

        if let Err(err) = out.write_all(&buf[..n]) {
            break Err(AppError::Io(err));
        }
        hasher.update(&buf[..n]);
        written = next;
    };

    if let Err(err) = copy_res {
        drop(out);
        let _ = fs::remove_file(&dst_path);
        return Err(err);
    }

    if let Err(err) = out.flush() {
        drop(out);
        let _ = fs::remove_file(&dst_path);
        return Err(AppError::Io(err));
    }
    drop(out);

    Ok((written, hex::encode(hasher.finalize())))
}

fn is_archive_read_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::Unsupported
    ) || err
        .get_ref()
        .is_some_and(|e| e.is::<zip::result::ZipError>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use sha2::{Digest, Sha256};
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn sha256_hex(data: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hex::encode(hasher.finalize())
    }

    enum ZipEntry<'a> {
        File {
            name: &'a str,
            data: &'a [u8],
            unix_mode: Option<u32>,
            compression: CompressionMethod,
        },
        Dir {
            name: &'a str,
            unix_mode: Option<u32>,
        },
    }

    fn write_zip(path: &Path, entries: &[ZipEntry<'_>]) {
        let file = File::create(path).expect("create test zip");
        let mut writer = ZipWriter::new(file);
        for entry in entries {
            match entry {
                ZipEntry::File {
                    name,
                    data,
                    unix_mode,
                    compression,
                } => {
                    let mut opts = SimpleFileOptions::default().compression_method(*compression);
                    if let Some(mode) = unix_mode {
                        opts = opts.unix_permissions(*mode);
                    }
                    writer.start_file(*name, opts).expect("start zip file");
                    writer.write_all(data).expect("write zip data");
                }
                ZipEntry::Dir { name, unix_mode } => {
                    let mut opts = SimpleFileOptions::default();
                    if let Some(mode) = unix_mode {
                        opts = opts.unix_permissions(*mode);
                    }
                    writer.add_directory(*name, opts).expect("add zip dir");
                }
            }
        }
        writer.finish().expect("finish test zip");
    }

    fn zip_file<'a>(name: &'a str, data: &'a [u8]) -> ZipEntry<'a> {
        ZipEntry::File {
            name,
            data,
            unix_mode: None,
            compression: CompressionMethod::Deflated,
        }
    }

    #[test]
    fn normalize_rel_path_accepts_valid_and_converts_backslashes() {
        assert_eq!(
            normalize_rel_path("BepInEx\\plugins\\Mod.dll").unwrap(),
            "BepInEx/plugins/Mod.dll"
        );
        assert_eq!(normalize_rel_path("mod.dll").unwrap(), "mod.dll");
        assert_eq!(normalize_rel_path("a/b/c.txt").unwrap(), "a/b/c.txt");
    }

    #[test]
    fn normalize_rel_path_rejects_unsafe_paths() {
        let cases = [
            "",
            "   ",
            "a\0b.dll",
            "/abs.dll",
            "\\\\server\\share\\evil.dll",
            "C:/evil.dll",
            "c:\\evil.dll",
            "a:b",
            "a//b.dll",
            "a/",
            ".",
            "..",
            "a/../b.dll",
            "a/./b.dll",
            "foo.",
            "foo ",
            "dir/foo./bar.dll",
            "CON",
            "con",
            "PRN.txt",
            "AUX",
            "nul.txt",
            "COM1.dll",
            "com9",
            "LPT1",
            "lpt9.cfg",
        ];
        for bad in cases {
            let err = normalize_rel_path(bad).expect_err(&format!("must reject {bad:?}"));
            assert!(
                matches!(err, AppError::UnsafeEntry { .. }),
                "expected UnsafeEntry for {bad:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn match_glob_handles_wildcards_case_and_empty_inputs() {
        assert!(match_glob("BepInEx/config/**", "bepinex/config/mod.cfg"));
        assert!(match_glob("BepInEx/config/**", "bepinex/config"));
        assert!(!match_glob("BepInEx/config/**", "bepinex/config2/mod.cfg"));
        assert!(match_glob(
            "BepInEx/config/**",
            "BEPINEX/CONFIG/sub/deep/mod.cfg"
        ));
        assert!(match_glob("a/**/b.dll", "a/b.dll"));
        assert!(match_glob("a/**/b.dll", "a/x/y/b.dll"));
        assert!(match_glob("plugins/*.dll", "Plugins/Foo.DLL"));
        assert!(!match_glob("plugins/*.dll", "Plugins/sub/Foo.dll"));
        assert!(!match_glob("*.dll", "dir/foo.dll"));
        assert!(!match_glob("", "a.dll"));
        assert!(!match_glob("*.dll", ""));
        assert!(should_preserve(
            "bepinex/config/test.cfg",
            &Vec::<String>::new()
        ));
        assert!(should_preserve("user/save.json", &["user/**".to_string()]));
        assert!(!should_preserve(
            "plugins/mod.dll",
            &["user/**".to_string()]
        ));
        assert!(should_exclude("docs/guide.md", &["docs/**".to_string()]));
        assert!(!should_exclude("plugins/mod.dll", &["docs/**".to_string()]));
    }

    #[test]
    fn limits_normalized_replaces_zeros_with_defaults() {
        let norm = ExtractLimits {
            max_files: 0,
            max_file_size: 0,
            max_total_size: 0,
        }
        .normalized();
        assert_eq!(norm.max_files, DEFAULT_MAX_FILES);
        assert_eq!(norm.max_file_size, DEFAULT_MAX_FILE_SIZE);
        assert_eq!(norm.max_total_size, DEFAULT_MAX_TOTAL_SIZE);

        let custom = ExtractLimits {
            max_files: 12,
            max_file_size: 34,
            max_total_size: 56,
        }
        .normalized();
        assert_eq!(custom.max_files, 12);
        assert_eq!(custom.max_file_size, 34);
        assert_eq!(custom.max_total_size, 56);
    }

    #[tokio::test]
    async fn stage_file_copies_hashes_and_places_with_precedence() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("downloaded.bin");
        let dest = tmp.path().join("dest");
        let payload = b"hello rainstaller payload".repeat(4000);
        fs::write(&src, &payload).unwrap();

        let token = CancellationToken::new();
        let opts = ExtractOptions {
            target_dir: "BepInEx/config".into(),
            target_name: Some("custom.cfg".into()),
            ..Default::default()
        };
        let staged = stage_file(
            src.clone(),
            dest.clone(),
            opts,
            Some("fallback.cfg".into()),
            ExtractLimits::default(),
            &token,
        )
        .await
        .expect("stage_file succeeds");

        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].rel_path, "BepInEx/config/custom.cfg");
        assert_eq!(staged[0].size, payload.len() as u64);
        assert_eq!(staged[0].sha256, sha256_hex(&payload));
        assert!(staged[0].preserve);
        assert_eq!(
            fs::read(dest.join("BepInEx/config/custom.cfg")).unwrap(),
            payload
        );

        let dest2 = tmp.path().join("dest2");
        let staged2 = stage_file(
            src.clone(),
            dest2.clone(),
            ExtractOptions::default(),
            Some("from_default.dll".into()),
            ExtractLimits::default(),
            &token,
        )
        .await
        .expect("default_filename fallback succeeds");
        assert_eq!(staged2[0].rel_path, "from_default.dll");
        assert!(!staged2[0].preserve);
        assert!(dest2.join("from_default.dll").exists());
    }

    #[tokio::test]
    async fn stage_file_rejects_directory_and_symlink_when_supported() {
        let tmp = TempDir::new().unwrap();
        let dir_src = tmp.path().join("a_dir");
        fs::create_dir(&dir_src).unwrap();
        let dest = tmp.path().join("dest");
        let token = CancellationToken::new();

        let err = stage_file(
            dir_src,
            dest.clone(),
            ExtractOptions::default(),
            None,
            ExtractLimits::default(),
            &token,
        )
        .await
        .expect_err("directory must be rejected");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");

        let target = tmp.path().join("real.txt");
        fs::write(&target, b"real").unwrap();
        let link = tmp.path().join("link.txt");
        #[cfg(windows)]
        let link_res = std::os::windows::fs::symlink_file(&target, &link);
        #[cfg(unix)]
        let link_res = std::os::unix::fs::symlink(&target, &link);

        if link_res.is_ok() {
            let err = stage_file(
                link,
                dest,
                ExtractOptions::default(),
                None,
                ExtractLimits::default(),
                &token,
            )
            .await
            .expect_err("symlink source must be rejected");
            assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");
        }
    }

    #[tokio::test]
    async fn stage_file_enforces_size_limits_and_cancel() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("big.bin");
        let payload = vec![0xABu8; 100_000];
        fs::write(&src, &payload).unwrap();
        let dest = tmp.path().join("dest");
        let token = CancellationToken::new();

        let err = stage_file(
            src.clone(),
            dest.clone(),
            ExtractOptions::default(),
            None,
            ExtractLimits {
                max_files: 10,
                max_file_size: 50_000,
                max_total_size: 200_000,
            },
            &token,
        )
        .await
        .expect_err("max_file_size must trigger");
        assert!(!matches!(err, AppError::Cancelled), "got {err:?}");

        let err = stage_file(
            src.clone(),
            dest.clone(),
            ExtractOptions::default(),
            None,
            ExtractLimits {
                max_files: 10,
                max_file_size: 200_000,
                max_total_size: 60_000,
            },
            &token,
        )
        .await
        .expect_err("max_total_size must trigger");
        assert!(!matches!(err, AppError::Cancelled), "got {err:?}");

        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = stage_file(
            src,
            dest,
            ExtractOptions::default(),
            None,
            ExtractLimits::default(),
            &cancelled,
        )
        .await
        .expect_err("cancelled token must fail");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
    }

    #[tokio::test]
    async fn stage_archive_rejects_zip_slip_even_outside_strip_prefix() {
        let tmp = TempDir::new().unwrap();
        let bad_cases = [
            "../evil.dll",
            "a/../../evil.dll",
            "/abs.dll",
            "C:\\evil.dll",
            "sub\\..\\evil.dll",
            "other/../evil.dll",
        ];

        for bad in bad_cases {
            let zip_path = tmp.path().join("slip.zip");
            let dest = tmp.path().join("out_slip");
            let _ = fs::remove_dir_all(&dest);
            write_zip(
                &zip_path,
                &[zip_file("Payload/good.dll", b"ok"), zip_file(bad, b"boom")],
            );

            let opts = ExtractOptions {
                archive_root: Some("Payload".into()),
                ..Default::default()
            };
            let err = stage_archive(
                zip_path,
                dest.clone(),
                opts,
                ExtractLimits::default(),
                &CancellationToken::new(),
            )
            .await
            .expect_err(&format!("zip-slip {bad:?} must fail"));
            assert!(
                matches!(err, AppError::UnsafeEntry { .. }),
                "expected UnsafeEntry for {bad:?}, got {err:?}"
            );
        }

        // Unsafe directory entry outside strip_prefix must also be rejected.
        let zip_path = tmp.path().join("slip_dir.zip");
        let dest = tmp.path().join("out_slip_dir");
        write_zip(
            &zip_path,
            &[
                zip_file("Payload/good.dll", b"ok"),
                ZipEntry::Dir {
                    name: "../evil_dir/",
                    unix_mode: None,
                },
            ],
        );
        let err = stage_archive(
            zip_path,
            dest,
            ExtractOptions {
                archive_root: Some("Payload".into()),
                ..Default::default()
            },
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("unsafe dir outside strip_prefix must fail");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");
    }

    fn patch_first_cd_unix_mode(zip_bytes: &mut [u8], unix_mode: u32) {
        let sig = [0x50, 0x4b, 0x01, 0x02];
        let pos = zip_bytes
            .windows(4)
            .position(|w| w == sig)
            .expect("central directory header exists");
        // version made by high byte = 3 (Unix)
        zip_bytes[pos + 5] = 3;
        // external file attributes (u32 LE) at offset 38: upper 16 bits hold POSIX st_mode
        let ext_attr = unix_mode << 16;
        zip_bytes[pos + 38..pos + 42].copy_from_slice(&ext_attr.to_le_bytes());
    }

    #[tokio::test]
    async fn stage_archive_rejects_symlink_and_fifo_entries() {
        let tmp = TempDir::new().unwrap();

        // Real symlink entry via ZipWriter::add_symlink
        let sym_zip = tmp.path().join("symlink.zip");
        {
            let file = File::create(&sym_zip).unwrap();
            let mut writer = ZipWriter::new(file);
            writer
                .add_symlink(
                    "BepInEx/plugins/link.dll",
                    "/etc/passwd",
                    SimpleFileOptions::default(),
                )
                .unwrap();
            writer.finish().unwrap();
        }
        {
            let mut verify = ZipArchive::new(File::open(&sym_zip).unwrap()).unwrap();
            let entry = verify.by_index(0).unwrap();
            assert!(
                entry.is_symlink() || entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000),
                "test fixture must contain a genuine symlink entry"
            );
        }
        let err = stage_archive(
            sym_zip,
            tmp.path().join("out_sym"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("symlink entry must be rejected");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");

        // Real FIFO entry (Unix mode 0o010644 patched into central directory external_attributes)
        let fifo_zip = tmp.path().join("fifo.zip");
        write_zip(
            &fifo_zip,
            &[ZipEntry::File {
                name: "BepInEx/plugins/pipe",
                data: b"",
                unix_mode: None,
                compression: CompressionMethod::Stored,
            }],
        );
        let mut raw = fs::read(&fifo_zip).unwrap();
        patch_first_cd_unix_mode(&mut raw, 0o010644);
        fs::write(&fifo_zip, &raw).unwrap();
        {
            let mut verify = ZipArchive::new(File::open(&fifo_zip).unwrap()).unwrap();
            let entry = verify.by_index(0).unwrap();
            assert_eq!(
                entry.unix_mode(),
                Some(0o010644),
                "test fixture must contain a genuine FIFO entry"
            );
        }
        let err = stage_archive(
            fifo_zip,
            tmp.path().join("out_fifo"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("FIFO entry must be rejected");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn stage_archive_rejects_case_insensitive_file_collision() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("dup.zip");
        write_zip(
            &zip_path,
            &[
                zip_file("BepInEx/Foo.dll", b"one"),
                zip_file("bepinex/foo.dll", b"two"),
            ],
        );
        let err = stage_archive(
            zip_path,
            tmp.path().join("out_dup"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("case-insensitive duplicate must fail");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn stage_archive_rejects_file_vs_dir_collisions_both_orders() {
        let tmp = TempDir::new().unwrap();

        let file_then_dir = tmp.path().join("file_then_dir.zip");
        write_zip(
            &file_then_dir,
            &[zip_file("a/b", b"file"), zip_file("a/b/c.dll", b"nested")],
        );
        let err = stage_archive(
            file_then_dir,
            tmp.path().join("out_fd"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("file then dir collision must fail");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");

        let dir_then_file = tmp.path().join("dir_then_file.zip");
        write_zip(
            &dir_then_file,
            &[zip_file("a/b/c.dll", b"nested"), zip_file("a/b", b"file")],
        );
        let err = stage_archive(
            dir_then_file,
            tmp.path().join("out_df"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("dir then file collision must fail");
        assert!(matches!(err, AppError::UnsafeEntry { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn stage_archive_enforces_deflate_bomb_actual_byte_caps() {
        let tmp = TempDir::new().unwrap();
        let zeros = vec![0u8; 2 * 1024 * 1024]; // 2 MiB zeros compresses tiny with deflate

        let single_zip = tmp.path().join("bomb_single.zip");
        write_zip(
            &single_zip,
            &[ZipEntry::File {
                name: "bomb.bin",
                data: &zeros,
                unix_mode: None,
                compression: CompressionMethod::Deflated,
            }],
        );
        let err = stage_archive(
            single_zip,
            tmp.path().join("out_bomb_single"),
            ExtractOptions::default(),
            ExtractLimits {
                max_files: 10,
                max_file_size: 512 * 1024,
                max_total_size: 10 * 1024 * 1024,
            },
            &CancellationToken::new(),
        )
        .await
        .expect_err("single file deflate bomb must fail");
        assert!(
            matches!(&err, AppError::Archive(msg) if msg.contains("maximum file size")),
            "got {err:?}"
        );

        let multi_chunk = vec![0u8; 400 * 1024];
        let multi_zip = tmp.path().join("bomb_total.zip");
        write_zip(
            &multi_zip,
            &[
                zip_file("a.bin", &multi_chunk),
                zip_file("b.bin", &multi_chunk),
                zip_file("c.bin", &multi_chunk),
            ],
        );
        let err = stage_archive(
            multi_zip,
            tmp.path().join("out_bomb_total"),
            ExtractOptions::default(),
            ExtractLimits {
                max_files: 10,
                max_file_size: 512 * 1024,
                max_total_size: 1024 * 1024,
            },
            &CancellationToken::new(),
        )
        .await
        .expect_err("total deflate bomb must fail");
        assert!(
            matches!(&err, AppError::Archive(msg) if msg.contains("maximum total size")),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn stage_archive_enforces_max_files_cap() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("many.zip");
        write_zip(
            &zip_path,
            &[
                zip_file("f1.txt", b"1"),
                zip_file("f2.txt", b"2"),
                zip_file("f3.txt", b"3"),
            ],
        );
        let err = stage_archive(
            zip_path,
            tmp.path().join("out_many"),
            ExtractOptions::default(),
            ExtractLimits {
                max_files: 2,
                max_file_size: 1024,
                max_total_size: 1024,
            },
            &CancellationToken::new(),
        )
        .await
        .expect_err("max_files cap must fail");
        assert!(
            matches!(&err, AppError::Archive(msg) if msg.contains("maximum file count")),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn stage_archive_handles_strip_prefix_metadata_exclude_preserve_and_sorting() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("mod.zip");
        write_zip(
            &zip_path,
            &[
                zip_file("OtherFolder/skip.dll", b"outside"),
                zip_file("package/manifest.json", b"{}"),
                zip_file("package/README.md", b"root readme"),
                zip_file("package/icon.png", b"png"),
                zip_file("package/LICENSE.txt", b"mit"),
                zip_file("package/plugins/README.md", b"nested readme"),
                zip_file("package/plugins/zeta.dll", b"zeta"),
                zip_file("package/plugins/alpha.dll", b"alpha"),
                zip_file("package/plugins/skip.pdb", b"debug"),
                zip_file("package/config/my.cfg", b"cfg"),
                zip_file("package/custom/keep.json", b"keep"),
            ],
        );
        let dest = tmp.path().join("out_mod");
        let opts = ExtractOptions {
            target_dir: "BepInEx".into(),
            archive_root: Some("PACKAGE/".into()),
            exclude: vec!["**/*.pdb".into()],
            preserve_paths: vec!["BepInEx/custom/**".into()],
            ..Default::default()
        };

        let staged = stage_archive(
            zip_path,
            dest.clone(),
            opts,
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect("stage_archive succeeds");

        let paths: Vec<&str> = staged.iter().map(|s| s.rel_path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "BepInEx/config/my.cfg",
                "BepInEx/custom/keep.json",
                "BepInEx/plugins/README.md",
                "BepInEx/plugins/alpha.dll",
                "BepInEx/plugins/zeta.dll",
            ]
        );
        assert!(staged[0].preserve, "built-in BepInEx/config/** preserve");
        assert!(staged[1].preserve, "custom preserve_paths");
        assert!(!staged[2].preserve);
        assert_eq!(staged[3].sha256, sha256_hex(b"alpha"));
        assert_eq!(staged[3].size, 5);
        assert!(!dest.join("BepInEx/manifest.json").exists());
        assert!(!dest.join("BepInEx/README.md").exists());
        assert!(!dest.join("BepInEx/plugins/skip.pdb").exists());
        assert!(dest.join("BepInEx/plugins/README.md").exists());
    }

    #[tokio::test]
    async fn stage_archive_rejects_empty_result_archive() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("empty_result.zip");
        write_zip(
            &zip_path,
            &[
                zip_file("manifest.json", b"{}"),
                zip_file("README.md", b"docs"),
            ],
        );
        let err = stage_archive(
            zip_path,
            tmp.path().join("out_empty"),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("empty staged result must fail");
        assert!(
            matches!(&err, AppError::Archive(msg) if msg.contains("no files")),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn stage_archive_applies_strip_components_and_errors_on_zero_match() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("nested.zip");
        write_zip(
            &zip_path,
            &[
                zip_file("Pkg/Sub/mod.dll", b"dll"),
                zip_file("Pkg/Sub/top.txt", b"txt"),
            ],
        );

        let staged = stage_archive(
            zip_path.clone(),
            tmp.path().join("out_ok"),
            ExtractOptions {
                target_dir: "BepInEx/plugins".into(),
                archive_root: Some("pkg".into()),
                strip_components: 1,
                ..Default::default()
            },
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect("strip_components succeeds");
        let paths: Vec<&str> = staged.iter().map(|s| s.rel_path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["BepInEx/plugins/mod.dll", "BepInEx/plugins/top.txt"]
        );

        let err_root = stage_archive(
            zip_path.clone(),
            tmp.path().join("out_bad_root"),
            ExtractOptions {
                archive_root: Some("Missing".into()),
                ..Default::default()
            },
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("zero-match archive_root must fail");
        assert!(matches!(err_root, AppError::Archive(_)));

        let err_strip = stage_archive(
            zip_path,
            tmp.path().join("out_bad_strip"),
            ExtractOptions {
                strip_components: 3,
                ..Default::default()
            },
            ExtractLimits::default(),
            &CancellationToken::new(),
        )
        .await
        .expect_err("over-strip must fail");
        assert!(matches!(err_strip, AppError::Archive(_)));
    }

    #[tokio::test]
    async fn stage_archive_honors_pre_and_mid_extract_cancellation() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("cancel.zip");
        let chunk = vec![0u8; 4 * 1024 * 1024]; // 4 MiB zeros -> tiny zip, many 64 KiB read chunks
        let mut entries = Vec::new();
        let names: Vec<String> = (0..16).map(|i| format!("files/part_{i:02}.bin")).collect();
        for name in &names {
            entries.push(ZipEntry::File {
                name,
                data: &chunk,
                unix_mode: None,
                compression: CompressionMethod::Deflated,
            });
        }
        write_zip(&zip_path, &entries);

        // Pre-cancelled token
        let pre_dest = tmp.path().join("pre_cancel");
        let pre_token = CancellationToken::new();
        pre_token.cancel();
        let err = stage_archive(
            zip_path.clone(),
            pre_dest.clone(),
            ExtractOptions::default(),
            ExtractLimits::default(),
            &pre_token,
        )
        .await
        .expect_err("pre-cancelled token must fail");
        assert!(matches!(err, AppError::Cancelled), "got {err:?}");
        assert!(!pre_dest.join("files/part_00.bin").exists());

        // Mid-extract cancellation
        let mid_dest = tmp.path().join("mid_cancel");
        let token = CancellationToken::new();
        let token_task = token.clone();
        let dest_task = mid_dest.clone();
        let task = tokio::spawn(async move {
            stage_archive(
                zip_path,
                dest_task,
                ExtractOptions::default(),
                ExtractLimits::default(),
                &token_task,
            )
            .await
        });

        let first_file = mid_dest.join("files/part_00.bin");
        let start = Instant::now();
        while !first_file.exists() && start.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        token.cancel();
        let res = task.await.expect("task should join");
        assert!(
            matches!(res, Err(AppError::Cancelled)),
            "expected Cancelled, got {res:?}"
        );
    }
}
