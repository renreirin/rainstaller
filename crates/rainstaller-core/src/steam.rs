//! Multi-library Steam detection and Valve KeyValues (VDF/ACF) parser.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{Game, GameDetect},
    error::{AppError, Result, map_io_error},
    platform,
};

pub const DEFAULT_STEAM_ROOT: &str = r"C:\Program Files (x86)\Steam";

/// Node in a Valve KeyValues (VDF/ACF) tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VdfNode {
    Value(String),
    Block(BTreeMap<String, VdfNode>),
}

impl VdfNode {
    /// Traverses nested blocks case-insensitively along `keys` (exact match fast path).
    pub fn get(&self, keys: &[&str]) -> Option<&VdfNode> {
        let mut cur = self;
        for key in keys {
            let block = cur.as_block()?;
            if let Some(exact) = block.get(*key) {
                cur = exact;
                continue;
            }
            let matched = block
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, node)| node)?;
            cur = matched;
        }
        Some(cur)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Value(s) => Some(s.as_str()),
            Self::Block(_) => None,
        }
    }

    pub fn as_block(&self) -> Option<&BTreeMap<String, VdfNode>> {
        match self {
            Self::Block(map) => Some(map),
            Self::Value(_) => None,
        }
    }
}

enum VdfToken {
    Str(String),
    LBrace,
    RBrace,
}

fn tokenize_vdf(data: &[u8]) -> Result<Vec<VdfToken>> {
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let n = data.len();

    while i < n {
        let c = data[i];
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
            continue;
        }
        if c == b'/' && i + 1 < n && data[i + 1] == b'/' {
            i += 2;
            while i < n && data[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'{' {
            tokens.push(VdfToken::LBrace);
            i += 1;
            continue;
        }
        if c == b'}' {
            tokens.push(VdfToken::RBrace);
            i += 1;
            continue;
        }
        if c == b'"' {
            i += 1;
            let mut buf = Vec::new();
            let mut closed = false;
            while i < n {
                let ch = data[i];
                if ch == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == b'\\' {
                    i += 1;
                    if i >= n {
                        return Err(AppError::InvalidInput(
                            "unterminated escape in VDF string".into(),
                        ));
                    }
                    let escaped = match data[i] {
                        b'\\' => b'\\',
                        b'"' => b'"',
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        other => other,
                    };
                    buf.push(escaped);
                    i += 1;
                    continue;
                }
                buf.push(ch);
                i += 1;
            }
            if !closed {
                return Err(AppError::InvalidInput(
                    "unterminated quoted string in VDF".into(),
                ));
            }
            let s = String::from_utf8(buf).map_err(|err| {
                AppError::InvalidInput(format!("invalid UTF-8 in VDF string: {err}"))
            })?;
            tokens.push(VdfToken::Str(s));
            continue;
        }

        let start = i;
        while i < n {
            let ch = data[i];
            if matches!(ch, b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'"') {
                break;
            }
            if ch == b'/' && i + 1 < n && data[i + 1] == b'/' {
                break;
            }
            i += 1;
        }
        let s = String::from_utf8(data[start..i].to_vec())
            .map_err(|err| AppError::InvalidInput(format!("invalid UTF-8 in VDF token: {err}")))?;
        tokens.push(VdfToken::Str(s));
    }

    Ok(tokens)
}

fn parse_vdf_block(
    tokens: &[VdfToken],
    mut pos: usize,
    stop_on_rbrace: bool,
) -> Result<(VdfNode, usize)> {
    let mut children = BTreeMap::new();
    while pos < tokens.len() {
        let key = match &tokens[pos] {
            VdfToken::RBrace => {
                if !stop_on_rbrace {
                    return Err(AppError::InvalidInput("unexpected '}' in VDF".into()));
                }
                return Ok((VdfNode::Block(children), pos + 1));
            }
            VdfToken::LBrace => {
                return Err(AppError::InvalidInput(
                    "unexpected '{' in VDF, expected key".into(),
                ));
            }
            VdfToken::Str(s) => s.clone(),
        };
        pos += 1;
        if pos >= tokens.len() {
            return Err(AppError::InvalidInput(format!(
                "unexpected EOF after key {key:?}"
            )));
        }

        match &tokens[pos] {
            VdfToken::Str(val) => {
                children.insert(key, VdfNode::Value(val.clone()));
                pos += 1;
            }
            VdfToken::LBrace => {
                let (child, next_pos) = parse_vdf_block(tokens, pos + 1, true)?;
                children.insert(key, child);
                pos = next_pos;
            }
            VdfToken::RBrace => {
                return Err(AppError::InvalidInput(format!(
                    "unexpected '}}' after key {key:?}"
                )));
            }
        }
    }

    if stop_on_rbrace {
        return Err(AppError::InvalidInput(
            "unexpected EOF in VDF, missing '}'".into(),
        ));
    }
    Ok((VdfNode::Block(children), pos))
}

/// Parses a Valve KeyValues (VDF/ACF) string into a root `VdfNode::Block`.
pub fn parse_vdf(input: &str) -> Result<VdfNode> {
    let stripped = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let tokens = tokenize_vdf(stripped.as_bytes())?;
    let (root, _) = parse_vdf_block(&tokens, 0, false)?;
    Ok(root)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DetectSource {
    AppManifest,
    FolderFallback,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectResult {
    pub path: Option<PathBuf>,
    pub verified: bool,
    pub source: DetectSource,
}

fn clean_os_path_str(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let normalized = if cfg!(windows) {
        trimmed.replace('/', "\\")
    } else {
        trimmed.replace('\\', "/")
    };
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(normalized)
    } else {
        out
    }
}

fn clean_os_path(path: &Path) -> PathBuf {
    clean_os_path_str(&path.to_string_lossy())
}

fn path_dedup_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn sorted_library_keys(children: &BTreeMap<String, VdfNode>) -> Vec<&str> {
    let mut keys: Vec<&str> = children.keys().map(String::as_str).collect();
    keys.sort_by(|a, b| {
        let da = is_digits(a);
        let db = is_digits(b);
        match (da, db) {
            (true, true) => {
                let na = a.parse::<u64>();
                let nb = b.parse::<u64>();
                match (na, nb) {
                    (Ok(x), Ok(y)) if x != y => x.cmp(&y),
                    _ => a.cmp(b),
                }
            }
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.cmp(b),
        }
    });
    keys
}

fn join_rel_slash(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains('\0') {
        return None;
    }
    let norm = rel.replace('\\', "/");
    if norm.starts_with('/') {
        return None;
    }
    let mut out = base.to_path_buf();
    for seg in norm.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        out.push(seg);
    }
    Some(out)
}

fn read_app_manifest_install_dir(acf_path: &Path) -> Option<String> {
    let raw = fs::read_to_string(acf_path).ok()?;
    let node = parse_vdf(&raw).ok()?;
    let val = node.get(&["AppState", "installdir"])?.as_str()?.trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn is_existing_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn load_library_roots_sync(raw_root: &Path) -> Result<Vec<PathBuf>> {
    if raw_root.as_os_str().is_empty() || raw_root.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(AppError::InvalidInput("empty steam root path".into()));
    }

    let steam_root = clean_os_path(raw_root);
    let mut seen = HashSet::new();
    seen.insert(path_dedup_key(&steam_root));
    let mut roots = vec![steam_root.clone()];

    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    let raw_vdf = match fs::read_to_string(&vdf_path) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(roots),
        Err(err) => return Err(map_io_error(err, &vdf_path)),
    };

    let root_node = parse_vdf(&raw_vdf).map_err(|err| {
        AppError::InvalidInput(format!(
            "parse libraryfolders.vdf {}: {err}",
            vdf_path.display()
        ))
    })?;
    let Some(lib_block) = root_node
        .get(&["libraryfolders"])
        .and_then(VdfNode::as_block)
    else {
        return Ok(roots);
    };

    for key in sorted_library_keys(lib_block) {
        let Some(entry) = lib_block.get(key) else {
            continue;
        };
        let candidate = entry
            .get(&["path"])
            .and_then(VdfNode::as_str)
            .or_else(|| if is_digits(key) { entry.as_str() } else { None });
        let Some(candidate) = candidate.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };

        let cleaned = clean_os_path_str(candidate);
        if seen.insert(path_dedup_key(&cleaned)) {
            roots.push(cleaned);
        }
    }

    Ok(roots)
}

fn canonical_or_dedup_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| clean_os_path(path));
    let raw = resolved.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(verbatim) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(verbatim)
    } else {
        resolved
    };
    path_dedup_key(&clean_os_path(&stripped))
}

/// Reports whether `dir` contains `executable` as an existing regular file.
pub fn verify_folder_sync(dir: &Path, executable: &str) -> bool {
    let exe_trimmed = executable.trim();
    if dir.as_os_str().is_empty()
        || dir.to_str().is_some_and(|s| s.trim().is_empty())
        || exe_trimmed.is_empty()
    {
        return false;
    }
    let Some(exe_path) = join_rel_slash(&clean_os_path(dir), exe_trimmed) else {
        return false;
    };
    fs::metadata(&exe_path).is_ok_and(|meta| meta.is_file())
}

#[derive(Clone)]
enum RootResolver {
    Default,
    Fixed(PathBuf),
}

/// Locates Steam library roots and game installations.
#[derive(Clone)]
pub struct SteamDetector {
    resolver: RootResolver,
}

impl SteamDetector {
    pub fn default_detector() -> Self {
        Self {
            resolver: RootResolver::Default,
        }
    }

    pub fn with_root(steam_root: PathBuf) -> Self {
        Self {
            resolver: RootResolver::Fixed(steam_root),
        }
    }

    async fn resolve_root(&self) -> Result<PathBuf> {
        match &self.resolver {
            RootResolver::Default => {
                if let Ok(Some(root)) = platform::read_steam_registry_path().await
                    && !root.as_os_str().is_empty()
                    && root.to_str().is_none_or(|s| !s.trim().is_empty())
                {
                    return Ok(root);
                }
                Ok(PathBuf::from(DEFAULT_STEAM_ROOT))
            }
            RootResolver::Fixed(path) => Ok(path.clone()),
        }
    }

    /// Returns all deduplicated Steam library root paths, always starting with the primary Steam root.
    pub async fn library_roots(&self) -> Result<Vec<PathBuf>> {
        let root = self.resolve_root().await?;
        tokio::task::spawn_blocking(move || load_library_roots_sync(&root)).await?
    }

    /// Returns `true` when `game` has a valid non-zero `steam_app_id` and `game_dir` resolves to
    /// the `steamapps/common/<installdir>` path declared in an `appmanifest_<appId>.acf` across
    /// the detected Steam libraries.
    pub async fn is_steam_managed_install(&self, game_dir: &Path, game: &Game) -> bool {
        let Some(app_id) = game.detect.steam_app_id.filter(|&id| id > 0) else {
            return false;
        };
        if game_dir.as_os_str().is_empty() || game_dir.to_str().is_some_and(|s| s.trim().is_empty())
        {
            return false;
        }
        let Ok(roots) = self.library_roots().await else {
            return false;
        };
        let target_dir = game_dir.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let target_key = canonical_or_dedup_key(&target_dir);
            let acf_name = format!("appmanifest_{app_id}.acf");
            for root in &roots {
                let Some(install_dir) =
                    read_app_manifest_install_dir(&root.join("steamapps").join(&acf_name))
                else {
                    continue;
                };
                let Some(candidate) =
                    join_rel_slash(&root.join("steamapps").join("common"), &install_dir)
                else {
                    continue;
                };
                if is_existing_dir(&candidate) && canonical_or_dedup_key(&candidate) == target_key {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    /// Searches all Steam libraries for the game using `appmanifest_<appId>.acf` first,
    /// then falls back to `steamapps/common/<steamFolderName>`.
    pub async fn detect_game(&self, detect: &GameDetect) -> Result<DetectResult> {
        let roots = self.library_roots().await?;
        let steam_app_id = detect.steam_app_id.filter(|&id| id > 0);
        let steam_folder_name = detect
            .steam_folder_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let executable = detect.executable.clone();

        tokio::task::spawn_blocking(move || -> Result<DetectResult> {
            if let Some(app_id) = steam_app_id {
                let acf_name = format!("appmanifest_{app_id}.acf");
                let mut unverified_acf: Option<PathBuf> = None;
                for root in &roots {
                    let Some(install_dir) =
                        read_app_manifest_install_dir(&root.join("steamapps").join(&acf_name))
                    else {
                        continue;
                    };
                    let Some(game_dir) =
                        join_rel_slash(&root.join("steamapps").join("common"), &install_dir)
                    else {
                        continue;
                    };
                    if !is_existing_dir(&game_dir) {
                        continue;
                    }
                    if verify_folder_sync(&game_dir, &executable) {
                        return Ok(DetectResult {
                            path: Some(game_dir),
                            verified: true,
                            source: DetectSource::AppManifest,
                        });
                    }
                    if unverified_acf.is_none() {
                        unverified_acf = Some(game_dir);
                    }
                }
                if let Some(path) = unverified_acf {
                    return Ok(DetectResult {
                        path: Some(path),
                        verified: false,
                        source: DetectSource::AppManifest,
                    });
                }
            }

            if let Some(folder_name) = steam_folder_name {
                let mut unverified_fallback: Option<PathBuf> = None;
                for root in &roots {
                    let Some(game_dir) =
                        join_rel_slash(&root.join("steamapps").join("common"), &folder_name)
                    else {
                        continue;
                    };
                    if !is_existing_dir(&game_dir) {
                        continue;
                    }
                    if verify_folder_sync(&game_dir, &executable) {
                        return Ok(DetectResult {
                            path: Some(game_dir),
                            verified: true,
                            source: DetectSource::FolderFallback,
                        });
                    }
                    if unverified_fallback.is_none() {
                        unverified_fallback = Some(game_dir);
                    }
                }
                if let Some(path) = unverified_fallback {
                    return Ok(DetectResult {
                        path: Some(path),
                        verified: false,
                        source: DetectSource::FolderFallback,
                    });
                }
            }

            Ok(DetectResult {
                path: None,
                verified: false,
                source: DetectSource::None,
            })
        })
        .await?
    }

    /// Reports whether `dir` contains `executable` as an existing regular file.
    pub async fn verify_folder(&self, dir: &Path, executable: &str) -> Result<bool> {
        let dir = dir.to_path_buf();
        let executable = executable.to_string();
        tokio::task::spawn_blocking(move || verify_folder_sync(&dir, &executable))
            .await
            .map_err(AppError::TaskJoin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn parse_vdf_handles_bom_comments_escapes_and_case_insensitive_lookup() {
        let input = "\u{FEFF}// header comment\n\
\"LibraryFolders\"\n\
{\n\
\t\"0\"\n\
\t{\n\
\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\
\t\t\"note\"\t\t\"line1\\nline2\\t\\\"quoted\\\"\\r\\x\"\n\
\t}\n\
\tunquoted_key unquoted_val // trailing comment\n\
}\n";

        let root = parse_vdf(input).expect("parse vdf");
        assert_eq!(
            root.get(&["libraryfolders", "0", "path"])
                .and_then(VdfNode::as_str),
            Some(r"C:\Program Files (x86)\Steam")
        );
        assert_eq!(
            root.get(&["LIBRARYFOLDERS", "0", "NOTE"])
                .and_then(VdfNode::as_str),
            Some("line1\nline2\t\"quoted\"\rx")
        );
        assert_eq!(
            root.get(&["LibraryFolders", "unquoted_key"])
                .and_then(VdfNode::as_str),
            Some("unquoted_val")
        );
        assert!(
            root.get(&["LibraryFolders", "0"])
                .and_then(VdfNode::as_block)
                .is_some()
        );
        assert!(
            root.get(&["LibraryFolders", "0", "path"])
                .and_then(VdfNode::as_block)
                .is_none()
        );
        assert!(root.get(&["missing"]).is_none());
    }

    #[test]
    fn parse_vdf_rejects_malformed_inputs() {
        let cases = [
            ("unterminated string", r#""key" "unterminated"#),
            ("unterminated escape", "\"key\" \"abc\\"),
            ("unexpected rbrace at root", "}"),
            ("unexpected lbrace for key", "{ \"a\" \"b\" }"),
            ("eof after key", r#""only_key""#),
            ("rbrace after key", r#""a" { "b" }"#),
            ("missing closing brace", r#""a" { "b" "c""#),
        ];

        for (label, input) in cases {
            let err = parse_vdf(input).expect_err(label);
            assert!(
                matches!(err, AppError::InvalidInput(_)),
                "{label}: expected InvalidInput, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn library_roots_missing_vdf_returns_only_primary_root() {
        let primary = TempDir::new().expect("primary");
        let detector = SteamDetector::with_root(primary.path().to_path_buf());
        let roots = detector.library_roots().await.expect("library roots");
        assert_eq!(roots, vec![primary.path().to_path_buf()]);
    }

    #[tokio::test]
    async fn library_roots_supports_modern_legacy_sorting_and_dedup() {
        let primary = TempDir::new().expect("primary");
        let lib2 = TempDir::new().expect("lib2");
        let lib10 = TempDir::new().expect("lib10");
        let steamapps = primary.path().join("steamapps");
        fs::create_dir_all(&steamapps).expect("mkdir steamapps");

        let p_primary = primary.path().to_string_lossy().replace('\\', "\\\\");
        let p_lib2 = lib2.path().to_string_lossy().replace('\\', "\\\\");
        let p_lib10 = lib10.path().to_string_lossy().replace('\\', "\\\\");
        let dup_variant = if cfg!(windows) {
            primary
                .path()
                .to_string_lossy()
                .to_uppercase()
                .replace('\\', "\\\\")
        } else {
            p_primary.clone()
        };

        let vdf = format!(
            "\"libraryfolders\"\n{{\n\
\t\"10\" \"{p_lib10}\"\n\
\t\"2\" {{ \"path\" \"{p_lib2}\" }}\n\
\t\"0\" {{ \"path\" \"{p_primary}\" }}\n\
\t\"1\" \"{dup_variant}\"\n\
\t\"contentstatsid\" \"12345\"\n\
}}\n"
        );
        fs::write(steamapps.join("libraryfolders.vdf"), vdf).expect("write vdf");

        let detector = SteamDetector::with_root(primary.path().to_path_buf());
        let roots = detector.library_roots().await.expect("library roots");
        assert_eq!(
            roots,
            vec![
                primary.path().to_path_buf(),
                lib2.path().to_path_buf(),
                lib10.path().to_path_buf(),
            ]
        );
    }

    #[tokio::test]
    async fn detect_game_prefers_verified_appmanifest_across_libraries() {
        let primary = TempDir::new().expect("primary");
        let secondary = TempDir::new().expect("secondary");

        let primary_sa = primary.path().join("steamapps");
        let secondary_sa = secondary.path().join("steamapps");
        fs::create_dir_all(&primary_sa).expect("mkdir primary sa");
        fs::create_dir_all(&secondary_sa).expect("mkdir secondary sa");

        let sec_escaped = secondary.path().to_string_lossy().replace('\\', "\\\\");
        fs::write(
            primary_sa.join("libraryfolders.vdf"),
            format!("\"libraryfolders\" {{ \"1\" {{ \"path\" \"{sec_escaped}\" }} }}\n"),
        )
        .expect("write libraryfolders");

        // Primary has unverified appmanifest match.
        fs::write(
            primary_sa.join("appmanifest_632360.acf"),
            "\"AppState\" { \"installdir\" \"RoR2_Unverified\" }\n",
        )
        .expect("write acf 1");
        fs::create_dir_all(primary_sa.join("common").join("RoR2_Unverified")).expect("mkdir 1");

        // Secondary has verified appmanifest match.
        fs::write(
            secondary_sa.join("appmanifest_632360.acf"),
            "\"AppState\" { \"installdir\" \"Risk of Rain 2\" }\n",
        )
        .expect("write acf 2");
        let real_game = secondary_sa.join("common").join("Risk of Rain 2");
        fs::create_dir_all(&real_game).expect("mkdir 2");
        fs::write(real_game.join("Risk of Rain 2.exe"), b"exe").expect("write exe");

        let detector = SteamDetector::with_root(primary.path().to_path_buf());
        let res = detector
            .detect_game(&GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            })
            .await
            .expect("detect game");

        assert_eq!(res.source, DetectSource::AppManifest);
        assert!(res.verified);
        assert_eq!(res.path.as_deref(), Some(real_game.as_path()));
    }

    #[tokio::test]
    async fn detect_game_returns_unverified_appmanifest_fallback_and_none() {
        let primary = TempDir::new().expect("primary");
        let sa = primary.path().join("steamapps");
        fs::create_dir_all(&sa).expect("mkdir sa");

        let detector = SteamDetector::with_root(primary.path().to_path_buf());
        let none = detector
            .detect_game(&GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            })
            .await
            .expect("detect none");
        assert_eq!(
            none,
            DetectResult {
                path: None,
                verified: false,
                source: DetectSource::None
            }
        );

        // Folder fallback without appmanifest
        let fallback_dir = sa.join("common").join("Risk of Rain 2");
        fs::create_dir_all(&fallback_dir).expect("mkdir fallback");
        let fb = detector
            .detect_game(&GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            })
            .await
            .expect("detect fallback");
        assert_eq!(fb.source, DetectSource::FolderFallback);
        assert!(!fb.verified);
        assert_eq!(fb.path.as_deref(), Some(fallback_dir.as_path()));

        // Appmanifest without exe beats folder fallback
        let acf_dir = sa.join("common").join("RoR2_ACF");
        fs::create_dir_all(&acf_dir).expect("mkdir acf");
        fs::write(
            sa.join("appmanifest_632360.acf"),
            "\"AppState\" { \"installdir\" \"RoR2_ACF\" }\n",
        )
        .expect("write acf");
        let acf = detector
            .detect_game(&GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            })
            .await
            .expect("detect acf");
        assert_eq!(acf.source, DetectSource::AppManifest);
        assert!(!acf.verified);
        assert_eq!(acf.path.as_deref(), Some(acf_dir.as_path()));
    }

    #[tokio::test]
    async fn verify_folder_checks_regular_file_only() {
        let dir = TempDir::new().expect("temp dir");
        fs::write(dir.path().join("Game.exe"), b"mz").expect("write exe");
        fs::create_dir_all(dir.path().join("SubDir.exe")).expect("mkdir fake exe");

        let detector = SteamDetector::with_root(dir.path().to_path_buf());
        assert!(
            detector
                .verify_folder(dir.path(), "Game.exe")
                .await
                .expect("verify ok")
        );
        assert!(
            !detector
                .verify_folder(dir.path(), "SubDir.exe")
                .await
                .expect("verify dir")
        );
        assert!(
            !detector
                .verify_folder(dir.path(), "Missing.exe")
                .await
                .expect("verify missing")
        );
        assert!(!verify_folder_sync(Path::new(""), "Game.exe"));
        assert!(!verify_folder_sync(dir.path(), "  "));
    }

    #[tokio::test]
    async fn is_steam_managed_install_matches_acf_dir_across_libraries() {
        let dir = TempDir::new().expect("temp dir");
        let steam_root = dir.path().join("Steam");
        let secondary_root = dir.path().join("SteamLib2");
        let primary_game = steam_root.join("steamapps").join("common").join("RoR2");
        let secondary_game = secondary_root.join("steamapps").join("common").join("GTFO");
        let unmanifested_game = steam_root.join("steamapps").join("common").join("NoAcf");
        let standalone_game = dir.path().join("Standalone").join("RoR2");

        for p in [
            &primary_game,
            &secondary_game,
            &unmanifested_game,
            &standalone_game,
        ] {
            fs::create_dir_all(p).expect("mkdir game");
        }
        fs::write(
            steam_root.join("steamapps").join("libraryfolders.vdf"),
            format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}\n",
                steam_root.to_string_lossy().replace('\\', "\\\\"),
                secondary_root.to_string_lossy().replace('\\', "\\\\"),
            ),
        )
        .expect("write vdf");
        fs::write(
            steam_root.join("steamapps").join("appmanifest_632360.acf"),
            "\"AppState\" { \"installdir\" \"RoR2\" }\n",
        )
        .expect("write primary acf");
        fs::write(
            secondary_root
                .join("steamapps")
                .join("appmanifest_493520.acf"),
            "\"AppState\" { \"installdir\" \"GTFO\" }\n",
        )
        .expect("write secondary acf");

        let detector = SteamDetector::with_root(steam_root);
        let ror2 = crate::catalog::Game {
            id: "ror2".into(),
            name: "Risk of Rain 2".into(),
            detect: GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("RoR2".into()),
                executable: "Risk of Rain 2.exe".into(),
            },
        };
        let gtfo = crate::catalog::Game {
            id: "gtfo".into(),
            name: "GTFO".into(),
            detect: GameDetect {
                steam_app_id: Some(493520),
                steam_folder_name: Some("GTFO".into()),
                executable: "GTFO.exe".into(),
            },
        };
        let no_acf = crate::catalog::Game {
            id: "no-acf".into(),
            name: "NoAcf".into(),
            detect: GameDetect {
                steam_app_id: Some(999999),
                steam_folder_name: Some("NoAcf".into()),
                executable: "NoAcf.exe".into(),
            },
        };
        let non_steam = crate::catalog::Game {
            id: "non-steam".into(),
            name: "NonSteam".into(),
            detect: GameDetect {
                steam_app_id: None,
                steam_folder_name: None,
                executable: "Game.exe".into(),
            },
        };

        assert!(
            detector
                .is_steam_managed_install(&primary_game, &ror2)
                .await
        );
        assert!(
            detector
                .is_steam_managed_install(&secondary_game, &gtfo)
                .await
        );
        assert!(
            !detector
                .is_steam_managed_install(&standalone_game, &ror2)
                .await
        );
        assert!(
            !detector
                .is_steam_managed_install(&unmanifested_game, &no_acf)
                .await
        );
        assert!(
            !detector
                .is_steam_managed_install(&primary_game, &non_steam)
                .await
        );
    }
}
