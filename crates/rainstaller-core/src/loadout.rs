//! Shareable co-op loadout codec, export helper, and diff planner.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::{Read, Write},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    catalog::{Catalog, Mod, validate_safe_id_segment},
    error::{AppError, Result},
    state::{GameState, State},
};

pub const LOADOUT_PREFIX: &str = "RAIN1-";
pub const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024;
pub const MAX_ENCODED_CHARS: usize = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutCode {
    pub game_id: String,
    pub mod_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportLoadoutResult {
    pub code: String,
    pub game_id: String,
    pub included_count: usize,
    pub skipped_unlisted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutConflictPair {
    pub mod_a: String,
    pub mod_b: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum LoadoutDisableReason {
    ExtraMod,
    ConflictsWith { target_ids: Vec<String> },
    DependsOnConflicting { conflicting_mod_ids: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutDisableItem {
    pub mod_id: String,
    pub reason: LoadoutDisableReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutUpdateItem {
    pub mod_id: String,
    pub from_version: String,
    pub to_version: String,
    pub was_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutUnsupportedItem {
    pub mod_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadoutPlan {
    pub game_id: String,
    pub keep_extra_mods: bool,
    pub game_in_catalog: bool,
    pub target_mod_ids: Vec<String>,
    pub install_and_enable: Vec<String>,
    pub update_and_enable: Vec<LoadoutUpdateItem>,
    pub enable: Vec<String>,
    pub disable: Vec<LoadoutDisableItem>,
    pub already_matched: Vec<String>,
    pub unknown_in_catalog: Vec<String>,
    pub internal_conflicts: Vec<LoadoutConflictPair>,
    pub unsupported_targets: Vec<LoadoutUnsupportedItem>,
}

impl LoadoutPlan {
    pub fn change_count(&self) -> usize {
        self.install_and_enable.len()
            + self.update_and_enable.len()
            + self.enable.len()
            + self.disable.len()
    }

    pub fn total_steps(&self) -> usize {
        usize::from(!self.disable.is_empty())
            + self.install_and_enable.len()
            + self.update_and_enable.len()
            + self.enable.len()
    }

    pub fn can_apply(&self) -> bool {
        self.game_in_catalog
            && !self.target_mod_ids.is_empty()
            && self.internal_conflicts.is_empty()
            && self.unsupported_targets.is_empty()
            && self.change_count() > 0
    }
}

fn validate_loadout_id(val: &str, label: &str, details: serde_json::Value) -> Result<()> {
    validate_safe_id_segment(val, label, details.clone())?;
    if val.contains(['\r', '\n']) {
        return Err(AppError::Validation {
            message: format!("{label} must not contain newline characters"),
            details: Some(details),
        });
    }
    Ok(())
}

/// Encodes a game ID and mod ID list into a compact `RAIN1-...` share code.
pub fn encode_loadout(game_id: &str, mod_ids: &[String]) -> Result<String> {
    validate_loadout_id(
        game_id,
        &format!("Game id {game_id:?}"),
        json!({ "gameId": game_id }),
    )?;

    let mut unique_ids = BTreeSet::new();
    for id in mod_ids {
        validate_loadout_id(id, &format!("Mod id {id:?}"), json!({ "modId": id }))?;
        unique_ids.insert(id.as_str());
    }
    if unique_ids.is_empty() {
        return Err(AppError::InvalidInput(
            "Loadout must include at least one mod".into(),
        ));
    }

    let prefix = format!("{game_id}-");
    let mut payload = String::from(game_id);
    for id in unique_ids {
        payload.push('\n');
        match id.strip_prefix(&prefix) {
            Some(suffix) if !suffix.is_empty() => payload.push_str(suffix),
            _ => {
                payload.push(':');
                payload.push_str(id);
            }
        }
    }

    if payload.len() > MAX_DECOMPRESSED_BYTES {
        return Err(AppError::InvalidInput(format!(
            "Loadout payload exceeds {MAX_DECOMPRESSED_BYTES} bytes"
        )));
    }

    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(payload.as_bytes())
        .map_err(|err| AppError::InvalidInput(format!("Failed to compress loadout: {err}")))?;
    let compressed = encoder
        .finish()
        .map_err(|err| AppError::InvalidInput(format!("Failed to finish loadout stream: {err}")))?;

    let crc = crc32fast::hash(&compressed);
    let mut frame = Vec::with_capacity(4 + compressed.len());
    frame.extend_from_slice(&crc.to_be_bytes());
    frame.extend_from_slice(&compressed);

    // Output is pure ASCII (`RAIN1-` + URL-safe base64), so byte length == char count.
    let encoded = format!("{LOADOUT_PREFIX}{}", URL_SAFE_NO_PAD.encode(&frame));
    if encoded.len() > MAX_ENCODED_CHARS {
        return Err(AppError::InvalidInput(format!(
            "Loadout code exceeds maximum length of {MAX_ENCODED_CHARS} characters"
        )));
    }

    Ok(encoded)
}

/// Fast clipboard check: strips ASCII whitespace while scanning at most `MAX_ENCODED_CHARS`
/// non-whitespace ASCII characters and returns `true` if the cleaned text begins with `LOADOUT_PREFIX`.
pub fn looks_like_loadout_code(input: &str) -> bool {
    let prefix = LOADOUT_PREFIX.as_bytes();
    let mut non_ws = 0usize;
    for ch in input.chars() {
        if ch.is_ascii_whitespace() {
            continue;
        }
        if !ch.is_ascii() {
            return false;
        }
        non_ws += 1;
        if non_ws > MAX_ENCODED_CHARS {
            return false;
        }
        if non_ws <= prefix.len() && ch as u8 != prefix[non_ws - 1] {
            return false;
        }
    }
    non_ws >= prefix.len()
}

/// Decodes and validates a `RAIN1-...` loadout share code.
pub fn decode_loadout(raw: &str) -> Result<LoadoutCode> {
    let mut cleaned = String::with_capacity(raw.len().min(MAX_ENCODED_CHARS));
    let mut char_count = 0usize;
    for c in raw.chars() {
        if !c.is_ascii_whitespace() {
            if char_count == MAX_ENCODED_CHARS {
                return Err(AppError::InvalidInput(format!(
                    "Loadout code exceeds maximum length of {MAX_ENCODED_CHARS} characters"
                )));
            }
            cleaned.push(c);
            char_count += 1;
        }
    }
    let b64 = cleaned.strip_prefix(LOADOUT_PREFIX).ok_or_else(|| {
        AppError::InvalidInput(format!("Loadout code must start with {LOADOUT_PREFIX:?}"))
    })?;
    let frame = URL_SAFE_NO_PAD
        .decode(b64)
        .map_err(|err| AppError::InvalidInput(format!("Invalid base64 in loadout code: {err}")))?;
    if frame.len() < 4 {
        return Err(AppError::InvalidInput(
            "Loadout code payload is truncated".into(),
        ));
    }

    let (crc_bytes, compressed) = frame.split_at(4);
    let expected_crc = u32::from_be_bytes([crc_bytes[0], crc_bytes[1], crc_bytes[2], crc_bytes[3]]);
    let actual_crc = crc32fast::hash(compressed);
    if actual_crc != expected_crc {
        return Err(AppError::InvalidInput(
            "Loadout code checksum mismatch".into(),
        ));
    }

    let mut decoder = DeflateDecoder::new(compressed);
    let mut decompressed = Vec::new();
    (&mut decoder)
        .take(MAX_DECOMPRESSED_BYTES as u64 + 1)
        .read_to_end(&mut decompressed)
        .map_err(|err| AppError::InvalidInput(format!("Invalid loadout deflate data: {err}")))?;
    if decompressed.len() > MAX_DECOMPRESSED_BYTES {
        return Err(AppError::InvalidInput(format!(
            "Loadout payload exceeds {MAX_DECOMPRESSED_BYTES} bytes"
        )));
    }
    if decoder.total_in() != compressed.len() as u64 {
        return Err(AppError::InvalidInput(
            "Loadout payload contains trailing bytes after compressed stream".into(),
        ));
    }

    let payload = String::from_utf8(decompressed)
        .map_err(|err| AppError::InvalidInput(format!("Loadout payload is not UTF-8: {err}")))?;
    let mut lines = payload.split('\n');
    let game_id = lines
        .next()
        .ok_or_else(|| AppError::InvalidInput("Loadout payload is empty".into()))?;
    validate_loadout_id(
        game_id,
        &format!("Game id {game_id:?}"),
        json!({ "gameId": game_id }),
    )?;

    let mut mod_ids = BTreeSet::new();
    for line in lines {
        if line.is_empty() {
            return Err(AppError::InvalidInput(
                "Loadout payload contains an empty mod entry".into(),
            ));
        }
        let mod_id = match line.strip_prefix(':') {
            Some(full_id) => full_id.to_string(),
            None => format!("{game_id}-{line}"),
        };
        validate_loadout_id(
            &mod_id,
            &format!("Mod id {mod_id:?}"),
            json!({ "modId": mod_id }),
        )?;
        mod_ids.insert(mod_id);
    }

    if mod_ids.is_empty() {
        return Err(AppError::InvalidInput(
            "Loadout code contains no mods".into(),
        ));
    }

    Ok(LoadoutCode {
        game_id: game_id.to_string(),
        mod_ids: mod_ids.into_iter().collect(),
    })
}

/// Exports currently enabled catalog mods for a game into a `RAIN1-...` loadout code.
pub fn export_game_loadout(
    cat: &Catalog,
    gs: &GameState,
    game_id: &str,
) -> Result<ExportLoadoutResult> {
    let catalog_ids: HashSet<&str> = cat
        .mods
        .iter()
        .filter(|m| m.game_id == game_id)
        .map(|m| m.id.as_str())
        .collect();

    let mut included = Vec::new();
    let mut skipped_unlisted = 0usize;
    for m in gs.mods.values() {
        if !m.enabled {
            continue;
        }
        if catalog_ids.contains(m.id.as_str()) {
            included.push(m.id.clone());
        } else {
            skipped_unlisted += 1;
        }
    }

    if included.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "No enabled catalog mods to export for game {game_id:?}"
        )));
    }

    let code = encode_loadout(game_id, &included)?;
    Ok(ExportLoadoutResult {
        code,
        game_id: game_id.to_string(),
        included_count: included.len(),
        skipped_unlisted,
    })
}

fn expand_catalog_targets_topo(
    cat_mods: &HashMap<&str, &Mod>,
    seeds: &BTreeSet<&str>,
) -> Vec<String> {
    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order = Vec::new();

    fn visit<'a>(
        id: &'a str,
        cat_mods: &HashMap<&'a str, &'a Mod>,
        color: &mut HashMap<&'a str, u8>,
        order: &mut Vec<String>,
    ) {
        if color.get(id).copied().unwrap_or(0) != 0 {
            return;
        }
        let Some(m) = cat_mods.get(id) else {
            return;
        };
        color.insert(id, 1);
        let mut deps: Vec<&str> = m.requires.iter().map(String::as_str).collect();
        deps.sort_unstable();
        for dep in deps {
            visit(dep, cat_mods, color, order);
        }
        color.insert(id, 2);
        order.push(id.to_string());
    }

    for &seed in seeds {
        visit(seed, cat_mods, &mut color, &mut order);
    }
    order
}

fn sort_installed_topo(gs: &GameState, candidates: &HashSet<String>) -> Vec<String> {
    let mut ids: Vec<&String> = candidates.iter().collect();
    ids.sort();

    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order = Vec::with_capacity(candidates.len());

    fn visit<'a>(
        id: &'a str,
        gs: &'a GameState,
        candidates: &HashSet<String>,
        color: &mut HashMap<&'a str, u8>,
        order: &mut Vec<String>,
    ) {
        if color.get(id).copied().unwrap_or(0) != 0 {
            return;
        }
        let Some(m) = gs.mods.get(id) else {
            return;
        };
        color.insert(id, 1);
        let mut deps: Vec<&str> = m.requires.iter().map(String::as_str).collect();
        deps.sort_unstable();
        for dep in deps {
            visit(dep, gs, candidates, color, order);
        }
        color.insert(id, 2);
        if candidates.contains(id) {
            order.push(id.to_string());
        }
    }

    for id in ids {
        visit(id.as_str(), gs, candidates, &mut color, &mut order);
    }
    order
}

fn insert_symmetric_edge<'a>(
    adj: &mut HashMap<&'a str, BTreeSet<&'a str>>,
    a: &'a str,
    b: &'a str,
) {
    if a != b {
        adj.entry(a).or_default().insert(b);
        adj.entry(b).or_default().insert(a);
    }
}

pub(crate) fn build_catalog_conflicts<'a>(
    cat: &'a Catalog,
    game_id: &str,
) -> HashMap<&'a str, BTreeSet<&'a str>> {
    let mut adj: HashMap<&'a str, BTreeSet<&'a str>> = HashMap::new();
    for m in cat.mods.iter().filter(|m| m.game_id == game_id) {
        for peer in &m.conflicts {
            insert_symmetric_edge(&mut adj, m.id.as_str(), peer.as_str());
        }
    }
    adj
}

pub(crate) fn extend_installed_conflicts<'a>(
    adj: &mut HashMap<&'a str, BTreeSet<&'a str>>,
    gs: &'a GameState,
    target_set: &HashSet<&str>,
) {
    for m in gs.mods.values() {
        // Catalog governs target mod versions; skip stale installed edges for targets.
        if target_set.contains(m.id.as_str()) {
            continue;
        }
        for peer in &m.conflicts {
            insert_symmetric_edge(adj, m.id.as_str(), peer.as_str());
        }
    }
}

fn plan_disables(
    gs: &GameState,
    target_set: &HashSet<&str>,
    sym_conflicts: &HashMap<&str, BTreeSet<&str>>,
    keep_extra_mods: bool,
) -> Vec<LoadoutDisableItem> {
    let enabled_extras: HashSet<String> = gs
        .mods
        .iter()
        .filter(|(id, m)| m.enabled && !target_set.contains(id.as_str()))
        .map(|(id, _)| id.clone())
        .collect();
    if enabled_extras.is_empty() {
        return Vec::new();
    }

    if !keep_extra_mods {
        let mut order = sort_installed_topo(gs, &enabled_extras);
        order.reverse();
        return order
            .into_iter()
            .map(|mod_id| LoadoutDisableItem {
                mod_id,
                reason: LoadoutDisableReason::ExtraMod,
            })
            .collect();
    }

    let mut direct_conflicts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in &enabled_extras {
        if let Some(peers) = sym_conflicts.get(id.as_str()) {
            let target_ids: Vec<String> = peers
                .iter()
                .filter(|peer| target_set.contains(**peer))
                .map(|peer| (*peer).to_string())
                .collect();
            if !target_ids.is_empty() {
                direct_conflicts.insert(id.clone(), target_ids);
            }
        }
    }
    if direct_conflicts.is_empty() {
        return Vec::new();
    }

    let mut rev_deps: HashMap<&str, Vec<&str>> = HashMap::new();
    for id in &enabled_extras {
        if let Some(m) = gs.mods.get(id) {
            for dep in &m.requires {
                if enabled_extras.contains(dep) {
                    rev_deps.entry(dep.as_str()).or_default().push(id.as_str());
                }
            }
        }
    }
    for deps in rev_deps.values_mut() {
        deps.sort_unstable();
    }

    let mut transitive_dependents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for conflict_id in direct_conflicts.keys() {
        let mut stack = vec![conflict_id.as_str()];
        let mut visited: HashSet<&str> = HashSet::new();
        visited.insert(conflict_id.as_str());
        while let Some(cur) = stack.pop() {
            if let Some(dependents) = rev_deps.get(cur) {
                for &dep in dependents {
                    if visited.insert(dep) {
                        if !direct_conflicts.contains_key(dep) {
                            transitive_dependents
                                .entry(dep.to_string())
                                .or_default()
                                .insert(conflict_id.clone());
                        }
                        stack.push(dep);
                    }
                }
            }
        }
    }

    let to_disable: HashSet<String> = direct_conflicts
        .keys()
        .chain(transitive_dependents.keys())
        .cloned()
        .collect();
    let mut order = sort_installed_topo(gs, &to_disable);
    order.reverse();

    order
        .into_iter()
        .map(|mod_id| {
            let reason = if let Some(target_ids) = direct_conflicts.remove(&mod_id) {
                LoadoutDisableReason::ConflictsWith { target_ids }
            } else {
                let conflicting_mod_ids = transitive_dependents
                    .remove(&mod_id)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default();
                LoadoutDisableReason::DependsOnConflicting {
                    conflicting_mod_ids,
                }
            };
            LoadoutDisableItem { mod_id, reason }
        })
        .collect()
}

/// Computes the deterministic diff plan for applying a decoded loadout without uninstalling anything.
pub fn plan_loadout(
    code: &LoadoutCode,
    cat: &Catalog,
    state: &State,
    keep_extra_mods: bool,
) -> LoadoutPlan {
    let game_in_catalog = cat.games.iter().any(|g| g.id == code.game_id);
    if !game_in_catalog {
        let unknown_in_catalog: Vec<String> = code
            .mod_ids
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        return LoadoutPlan {
            game_id: code.game_id.clone(),
            keep_extra_mods,
            game_in_catalog: false,
            target_mod_ids: Vec::new(),
            install_and_enable: Vec::new(),
            update_and_enable: Vec::new(),
            enable: Vec::new(),
            disable: Vec::new(),
            already_matched: Vec::new(),
            unknown_in_catalog,
            internal_conflicts: Vec::new(),
            unsupported_targets: Vec::new(),
        };
    }

    let gs = state.games.get(&code.game_id);
    let cat_mods: HashMap<&str, &Mod> = cat
        .mods
        .iter()
        .filter(|m| m.game_id == code.game_id)
        .map(|m| (m.id.as_str(), m))
        .collect();

    let mut known_seeds: BTreeSet<&str> = BTreeSet::new();
    let mut unknown_set: BTreeSet<String> = BTreeSet::new();
    for id in &code.mod_ids {
        if cat_mods.contains_key(id.as_str()) {
            known_seeds.insert(id.as_str());
        } else {
            unknown_set.insert(id.clone());
        }
    }

    let target_mod_ids = expand_catalog_targets_topo(&cat_mods, &known_seeds);
    let target_set: HashSet<&str> = target_mod_ids.iter().map(String::as_str).collect();
    let mut conflicts = build_catalog_conflicts(cat, &code.game_id);

    let mut conflict_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for a in &target_mod_ids {
        if let Some(peers) = conflicts.get(a.as_str()) {
            for &b in peers {
                if target_set.contains(b) && a.as_str() < b {
                    conflict_pairs.insert((a.clone(), b.to_string()));
                }
            }
        }
    }
    let internal_conflicts: Vec<LoadoutConflictPair> = conflict_pairs
        .into_iter()
        .map(|(mod_a, mod_b)| LoadoutConflictPair { mod_a, mod_b })
        .collect();

    let mut unsupported_targets = Vec::new();
    let mut install_and_enable = Vec::new();
    let mut update_and_enable = Vec::new();
    let mut enable = Vec::new();
    let mut already_matched = Vec::new();

    for id in &target_mod_ids {
        let cm = cat_mods[id.as_str()];
        let mut reasons = Vec::new();
        if cm.unsupported_strategy {
            reasons.push(format!(
                "unsupported install strategy {}",
                cm.install.install_type
            ));
        }
        if cm.requires_app_update {
            let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
            reasons.push(format!("requires Rainstaller >= {min}"));
        }
        if !reasons.is_empty() {
            unsupported_targets.push(LoadoutUnsupportedItem {
                mod_id: id.clone(),
                reason: reasons.join("; "),
            });
        }

        match gs.and_then(|g| g.mods.get(id.as_str())) {
            None => install_and_enable.push(id.clone()),
            Some(inst) if inst.version != cm.version => {
                update_and_enable.push(LoadoutUpdateItem {
                    mod_id: id.clone(),
                    from_version: inst.version.clone(),
                    to_version: cm.version.clone(),
                    was_enabled: inst.enabled,
                });
            }
            Some(inst) if !inst.enabled => enable.push(id.clone()),
            Some(_) => already_matched.push(id.clone()),
        }
    }

    let disable = match gs {
        Some(gs) => {
            extend_installed_conflicts(&mut conflicts, gs, &target_set);
            plan_disables(gs, &target_set, &conflicts, keep_extra_mods)
        }
        None => Vec::new(),
    };

    LoadoutPlan {
        game_id: code.game_id.clone(),
        keep_extra_mods,
        game_in_catalog: true,
        target_mod_ids,
        install_and_enable,
        update_and_enable,
        enable,
        disable,
        already_matched,
        unknown_in_catalog: unknown_set.into_iter().collect(),
        internal_conflicts,
        unsupported_targets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CoreEngine,
        catalog::{Game, GameDetect, ModDownload, ModInstall},
        state::{InstalledMod, ModStatus},
    };
    use tempfile::TempDir;

    fn make_game(id: &str) -> Game {
        Game {
            id: id.into(),
            name: format!("Game {id}"),
            detect: GameDetect {
                steam_app_id: Some(123),
                steam_folder_name: Some(id.into()),
                executable: format!("{id}.exe"),
            },
        }
    }

    fn make_mod(
        game_id: &str,
        id: &str,
        version: &str,
        requires: &[&str],
        conflicts: &[&str],
    ) -> Mod {
        Mod {
            id: id.into(),
            game_id: game_id.into(),
            name: id.into(),
            summary: String::new(),
            description: None,
            author: None,
            version: version.into(),
            role: Some("mod".into()),
            tags: vec![],
            min_app_version: None,
            requires: requires.iter().map(|s| (*s).to_string()).collect(),
            conflicts: conflicts.iter().map(|s| (*s).to_string()).collect(),
            recommends: vec![],
            download: ModDownload {
                urls: vec![format!("https://example.invalid/{id}.zip")],
                filename: format!("{id}.zip"),
                size_bytes: 100,
                sha256: "a".repeat(64),
            },
            install: ModInstall {
                install_type: "archive".into(),
                target_dir: "BepInEx".into(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: vec![],
                preserve_paths: vec![],
            },
            unsupported_strategy: false,
            requires_app_update: false,
        }
    }

    fn make_installed(
        game_id: &str,
        id: &str,
        version: &str,
        enabled: bool,
        requires: &[&str],
        conflicts: &[&str],
    ) -> InstalledMod {
        InstalledMod {
            id: id.into(),
            game_id: game_id.into(),
            name: id.into(),
            version: version.into(),
            role: "mod".into(),
            enabled,
            status: ModStatus::Ok,
            requires: requires.iter().map(|s| (*s).to_string()).collect(),
            conflicts: conflicts.iter().map(|s| (*s).to_string()).collect(),
            installed_at: String::new(),
            updated_at: String::new(),
            files: vec![],
        }
    }

    fn make_catalog(games: Vec<Game>, mods: Vec<Mod>) -> Catalog {
        Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games,
            mods,
        }
    }

    fn frame_raw(compressed: &[u8], crc: u32) -> String {
        let mut frame = Vec::with_capacity(4 + compressed.len());
        frame.extend_from_slice(&crc.to_be_bytes());
        frame.extend_from_slice(compressed);
        format!("{LOADOUT_PREFIX}{}", URL_SAFE_NO_PAD.encode(&frame))
    }

    fn compress_payload(payload: &str) -> Vec<u8> {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload.as_bytes()).expect("write");
        enc.finish().expect("finish")
    }

    #[test]
    fn round_trip_prefixed_non_prefixed_mixed_dedup_and_sort() {
        let prefixed = vec!["ror2-zeta".into(), "ror2-alpha".into(), "ror2-zeta".into()];
        let code = encode_loadout("ror2", &prefixed).expect("encode prefixed");
        assert!(code.starts_with(LOADOUT_PREFIX));
        let decoded = decode_loadout(&code).expect("decode prefixed");
        assert_eq!(
            decoded,
            LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-alpha".into(), "ror2-zeta".into()],
            }
        );

        let non_prefixed = vec!["bepinex".into(), "lib-core".into()];
        let code = encode_loadout("ror2", &non_prefixed).expect("encode non-prefixed");
        let decoded = decode_loadout(&code).expect("decode non-prefixed");
        assert_eq!(
            decoded,
            LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["bepinex".into(), "lib-core".into()],
            }
        );

        let mixed = vec![
            "ror2-zmod".into(),
            "custom-mod".into(),
            "ror2-amod".into(),
            "custom-mod".into(),
            "ror2-".into(),
        ];
        let code = encode_loadout("ror2", &mixed).expect("encode mixed");
        let decoded = decode_loadout(&code).expect("decode mixed");
        assert_eq!(
            decoded,
            LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec![
                    "custom-mod".into(),
                    "ror2-".into(),
                    "ror2-amod".into(),
                    "ror2-zmod".into(),
                ],
            }
        );
    }

    #[test]
    fn decode_tolerates_ascii_whitespace() {
        let code = encode_loadout("ror2", &["ror2-a".into(), "other".into()]).expect("encode");
        let mid = code.len() / 2;
        let wrapped = format!("  \t{}\r\n  {} \n\t ", &code[..mid], &code[mid..]);
        let decoded = decode_loadout(&wrapped).expect("decode wrapped");
        assert_eq!(decoded.game_id, "ror2");
        assert_eq!(decoded.mod_ids, vec!["other", "ror2-a"]);
    }

    #[test]
    fn decode_rejects_malformed_inputs_bombs_and_bad_ids() {
        // Bad/missing prefix.
        assert!(decode_loadout("BAD-abc").is_err());
        assert!(decode_loadout("abc").is_err());
        // Invalid base64.
        assert!(decode_loadout("RAIN1-***invalid***").is_err());
        // Payload shorter than 4 bytes.
        assert!(
            decode_loadout(&format!(
                "{LOADOUT_PREFIX}{}",
                URL_SAFE_NO_PAD.encode([1, 2, 3])
            ))
            .is_err()
        );
        // Corrupted CRC32 rejected before inflate (garbage deflate bytes).
        let bad_crc_code = frame_raw(b"\xff\xfe\xfd", 0xDEADBEEF);
        let crc_err = decode_loadout(&bad_crc_code).expect_err("bad crc must fail");
        assert!(
            crc_err.to_string().contains("checksum"),
            "expected checksum error before inflate, got: {crc_err}"
        );
        // Malformed raw deflate bytes with valid CRC32.
        let garbage = b"\xff\xfe\xfd\xfc";
        let bad_deflate = frame_raw(garbage, crc32fast::hash(garbage));
        let inflate_err = decode_loadout(&bad_deflate).expect_err("bad deflate must fail");
        assert!(
            inflate_err.to_string().contains("deflate"),
            "expected deflate error, got: {inflate_err}"
        );
        // Decompression bomb (>64 KiB decompressed with valid CRC32).
        let bomb_payload = format!("ror2\n{}", "a".repeat(MAX_DECOMPRESSED_BYTES + 1));
        let bomb_compressed = compress_payload(&bomb_payload);
        let bomb_code = frame_raw(&bomb_compressed, crc32fast::hash(&bomb_compressed));
        let bomb_err = decode_loadout(&bomb_code).expect_err("bomb must fail");
        assert!(
            bomb_err.to_string().contains("bytes"),
            "expected size limit error, got: {bomb_err}"
        );
        // Oversized encoded input (>128 KiB chars) rejected before Base64 decode.
        let oversized = format!("{LOADOUT_PREFIX}{}", "A".repeat(MAX_ENCODED_CHARS));
        let oversized_err = decode_loadout(&oversized).expect_err("oversized input must fail");
        assert!(
            oversized_err.to_string().contains("maximum length"),
            "expected maximum length error, got: {oversized_err}"
        );
        // Trailing bytes after valid DEFLATE stream (with recomputed CRC32).
        let mut with_trailing = compress_payload("ror2\na");
        with_trailing.extend_from_slice(b"\x00");
        let trailing_code = frame_raw(&with_trailing, crc32fast::hash(&with_trailing));
        let trailing_err = decode_loadout(&trailing_code).expect_err("trailing bytes must fail");
        assert!(
            trailing_err.to_string().contains("trailing bytes"),
            "expected trailing bytes error, got: {trailing_err}"
        );

        // Invalid game_id / mod_id values in both encode and decode.
        for bad in ["", "   ", "..", "a/b", "a:b", "CON"] {
            assert!(
                encode_loadout(bad, &["ror2-a".into()]).is_err(),
                "encode should reject game_id {bad:?}"
            );
            assert!(
                encode_loadout("ror2", &[bad.to_string()]).is_err(),
                "encode should reject mod_id {bad:?}"
            );
            let raw_bad_game = compress_payload(&format!("{bad}\na"));
            assert!(
                decode_loadout(&frame_raw(&raw_bad_game, crc32fast::hash(&raw_bad_game))).is_err(),
                "decode should reject game_id {bad:?}"
            );
            let raw_bad_mod = compress_payload(&format!("ror2\n:{bad}"));
            assert!(
                decode_loadout(&frame_raw(&raw_bad_mod, crc32fast::hash(&raw_bad_mod))).is_err(),
                "decode should reject mod_id {bad:?}"
            );
        }

        // Empty mod list.
        assert!(encode_loadout("ror2", &[]).is_err());
        let no_mods = compress_payload("ror2");
        assert!(decode_loadout(&frame_raw(&no_mods, crc32fast::hash(&no_mods))).is_err());
        let trailing_nl = compress_payload("ror2\n");
        assert!(decode_loadout(&frame_raw(&trailing_nl, crc32fast::hash(&trailing_nl))).is_err());
    }

    #[test]
    fn export_game_loadout_filters_catalog_enabled_mods_and_errors_when_empty() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-a", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-b", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-c", "1.0.0", &[], &[]),
            ],
        );

        let mut gs = GameState::default();
        gs.mods.insert(
            "ror2-a".into(),
            make_installed("ror2", "ror2-a", "1.0.0", true, &[], &[]),
        );
        gs.mods.insert(
            "ror2-b".into(),
            make_installed("ror2", "ror2-b", "1.0.0", false, &[], &[]),
        );
        gs.mods.insert(
            "unlisted".into(),
            make_installed("ror2", "unlisted", "1.0.0", true, &[], &[]),
        );

        let exported = export_game_loadout(&cat, &gs, "ror2").expect("export ok");
        assert_eq!(exported.game_id, "ror2");
        assert_eq!(exported.included_count, 1);
        assert_eq!(exported.skipped_unlisted, 1);
        assert_eq!(
            decode_loadout(&exported.code)
                .expect("decode exported")
                .mod_ids,
            vec!["ror2-a"]
        );

        // No enabled catalog mods (only disabled + unlisted).
        gs.mods.get_mut("ror2-a").unwrap().enabled = false;
        assert!(export_game_loadout(&cat, &gs, "ror2").is_err());
    }

    #[test]
    fn plan_loadout_expands_transitive_deps_in_topo_order() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-base", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-mid", "1.0.0", &["ror2-base"], &[]),
                make_mod("ror2", "ror2-top", "1.0.0", &["ror2-mid"], &[]),
            ],
        );
        let code = LoadoutCode {
            game_id: "ror2".into(),
            mod_ids: vec!["ror2-top".into()],
        };
        let plan = plan_loadout(&code, &cat, &State::default(), false);
        assert_eq!(
            plan.target_mod_ids,
            vec!["ror2-base", "ror2-mid", "ror2-top"]
        );
        assert_eq!(
            plan.install_and_enable,
            vec!["ror2-base", "ror2-mid", "ror2-top"]
        );
        assert!(plan.can_apply());
    }

    #[test]
    fn plan_loadout_detects_direct_and_transitive_internal_conflicts() {
        // Direct conflict.
        let cat_direct = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-a", "1.0.0", &[], &["ror2-b"]),
                make_mod("ror2", "ror2-b", "1.0.0", &[], &[]),
            ],
        );
        let plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-b".into(), "ror2-a".into()],
            },
            &cat_direct,
            &State::default(),
            true,
        );
        assert_eq!(
            plan.internal_conflicts,
            vec![LoadoutConflictPair {
                mod_a: "ror2-a".into(),
                mod_b: "ror2-b".into(),
            }]
        );
        assert!(!plan.can_apply());

        // Transitive conflict via requires.
        let cat_trans = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-dep-a", "1.0.0", &[], &["ror2-dep-b"]),
                make_mod("ror2", "ror2-dep-b", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-top-a", "1.0.0", &["ror2-dep-a"], &[]),
                make_mod("ror2", "ror2-top-b", "1.0.0", &["ror2-dep-b"], &[]),
            ],
        );
        let plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-top-a".into(), "ror2-top-b".into()],
            },
            &cat_trans,
            &State::default(),
            true,
        );
        assert_eq!(
            plan.internal_conflicts,
            vec![LoadoutConflictPair {
                mod_a: "ror2-dep-a".into(),
                mod_b: "ror2-dep-b".into(),
            }]
        );
        assert!(!plan.can_apply());
    }

    #[test]
    fn plan_loadout_handles_keep_extra_mods_false_and_true() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-target", "1.0.0", &[], &["ror2-conflict"]),
                make_mod("ror2", "ror2-conflict", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-mid", "1.0.0", &["ror2-conflict"], &[]),
                make_mod("ror2", "ror2-leaf", "1.0.0", &["ror2-mid"], &[]),
                make_mod("ror2", "ror2-peaceful", "1.0.0", &[], &[]),
            ],
        );
        let mut state = State::default();
        let gs = state.ensure_game("ror2");
        gs.mods.insert(
            "ror2-conflict".into(),
            make_installed("ror2", "ror2-conflict", "1.0.0", true, &[], &[]),
        );
        gs.mods.insert(
            "ror2-mid".into(),
            make_installed("ror2", "ror2-mid", "1.0.0", true, &["ror2-conflict"], &[]),
        );
        gs.mods.insert(
            "ror2-leaf".into(),
            make_installed("ror2", "ror2-leaf", "1.0.0", true, &["ror2-mid"], &[]),
        );
        gs.mods.insert(
            "ror2-peaceful".into(),
            make_installed("ror2", "ror2-peaceful", "1.0.0", true, &[], &[]),
        );

        let code = LoadoutCode {
            game_id: "ror2".into(),
            mod_ids: vec!["ror2-target".into()],
        };

        // keep_extra_mods == false disables all enabled extras in reverse topo order.
        let replace_plan = plan_loadout(&code, &cat, &state, false);
        assert_eq!(replace_plan.disable.len(), 4);
        assert!(
            replace_plan
                .disable
                .iter()
                .all(|d| d.reason == LoadoutDisableReason::ExtraMod)
        );
        let pos = |id: &str| {
            replace_plan
                .disable
                .iter()
                .position(|d| d.mod_id == id)
                .unwrap()
        };
        assert!(pos("ror2-leaf") < pos("ror2-mid"));
        assert!(pos("ror2-mid") < pos("ror2-conflict"));

        // keep_extra_mods == true keeps peaceful enabled, disables conflicting + transitive dependents in reverse topo order.
        let keep_plan = plan_loadout(&code, &cat, &state, true);
        assert_eq!(
            keep_plan.disable,
            vec![
                LoadoutDisableItem {
                    mod_id: "ror2-leaf".into(),
                    reason: LoadoutDisableReason::DependsOnConflicting {
                        conflicting_mod_ids: vec!["ror2-conflict".into()],
                    },
                },
                LoadoutDisableItem {
                    mod_id: "ror2-mid".into(),
                    reason: LoadoutDisableReason::DependsOnConflicting {
                        conflicting_mod_ids: vec!["ror2-conflict".into()],
                    },
                },
                LoadoutDisableItem {
                    mod_id: "ror2-conflict".into(),
                    reason: LoadoutDisableReason::ConflictsWith {
                        target_ids: vec!["ror2-target".into()],
                    },
                },
            ]
        );
    }

    #[test]
    fn plan_loadout_classifies_updates_enables_matches_and_zero_change() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-upd-on", "2.0.0", &[], &[]),
                make_mod("ror2", "ror2-upd-off", "2.0.0", &[], &[]),
                make_mod("ror2", "ror2-en", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-ok", "1.0.0", &[], &[]),
            ],
        );
        let mut state = State::default();
        let gs = state.ensure_game("ror2");
        gs.mods.insert(
            "ror2-upd-on".into(),
            make_installed("ror2", "ror2-upd-on", "1.0.0", true, &[], &[]),
        );
        gs.mods.insert(
            "ror2-upd-off".into(),
            make_installed("ror2", "ror2-upd-off", "1.0.0", false, &[], &[]),
        );
        gs.mods.insert(
            "ror2-en".into(),
            make_installed("ror2", "ror2-en", "1.0.0", false, &[], &[]),
        );
        gs.mods.insert(
            "ror2-ok".into(),
            make_installed("ror2", "ror2-ok", "1.0.0", true, &[], &[]),
        );

        let plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec![
                    "ror2-upd-on".into(),
                    "ror2-upd-off".into(),
                    "ror2-en".into(),
                    "ror2-ok".into(),
                ],
            },
            &cat,
            &state,
            true,
        );
        assert_eq!(
            plan.update_and_enable,
            vec![
                LoadoutUpdateItem {
                    mod_id: "ror2-upd-off".into(),
                    from_version: "1.0.0".into(),
                    to_version: "2.0.0".into(),
                    was_enabled: false,
                },
                LoadoutUpdateItem {
                    mod_id: "ror2-upd-on".into(),
                    from_version: "1.0.0".into(),
                    to_version: "2.0.0".into(),
                    was_enabled: true,
                },
            ]
        );
        assert_eq!(plan.enable, vec!["ror2-en"]);
        assert_eq!(plan.already_matched, vec!["ror2-ok"]);
        assert_eq!(plan.change_count(), 3);
        assert!(plan.can_apply());

        // Zero-change plan cannot apply.
        let noop_plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-ok".into()],
            },
            &cat,
            &state,
            true,
        );
        assert_eq!(noop_plan.change_count(), 0);
        assert_eq!(noop_plan.already_matched, vec!["ror2-ok"]);
        assert!(!noop_plan.can_apply());
    }

    #[test]
    fn plan_loadout_unknown_and_unsupported_targets_rules() {
        let mut unsupported_mod = make_mod("ror2", "ror2-unsup", "1.0.0", &[], &[]);
        unsupported_mod.install.install_type = "custom-v2".into();
        unsupported_mod.unsupported_strategy = true;

        let mut app_update_mod = make_mod("ror2", "ror2-newapp", "1.0.0", &[], &[]);
        app_update_mod.min_app_version = Some("9.0.0".into());
        app_update_mod.requires_app_update = true;

        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-known", "1.0.0", &[], &[]),
                unsupported_mod,
                app_update_mod,
            ],
        );

        // Partial unknown is non-fatal when known changes exist.
        let partial = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-known".into(), "ror2-missing".into()],
            },
            &cat,
            &State::default(),
            true,
        );
        assert_eq!(partial.unknown_in_catalog, vec!["ror2-missing"]);
        assert!(partial.can_apply());

        // All unknown blocks apply.
        let all_unknown = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-missing".into()],
            },
            &cat,
            &State::default(),
            true,
        );
        assert!(!all_unknown.can_apply());

        // Game missing from catalog blocks apply.
        let missing_game = plan_loadout(
            &LoadoutCode {
                game_id: "other-game".into(),
                mod_ids: vec!["ror2-known".into()],
            },
            &cat,
            &State::default(),
            true,
        );
        assert!(!missing_game.game_in_catalog);
        assert_eq!(missing_game.unknown_in_catalog, vec!["ror2-known"]);
        assert!(!missing_game.can_apply());

        // unsupported_strategy and requires_app_update block apply.
        let unsup = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-unsup".into(), "ror2-newapp".into()],
            },
            &cat,
            &State::default(),
            true,
        );
        assert_eq!(unsup.unsupported_targets.len(), 2);
        assert_eq!(unsup.unsupported_targets[0].mod_id, "ror2-newapp");
        assert!(unsup.unsupported_targets[0].reason.contains("9.0.0"));
        assert_eq!(unsup.unsupported_targets[1].mod_id, "ror2-unsup");
        assert!(unsup.unsupported_targets[1].reason.contains("custom-v2"));
        assert!(!unsup.can_apply());
    }

    #[tokio::test]
    async fn core_engine_export_loadout_uses_catalog_and_state() {
        let dir = TempDir::new().expect("temp dir");
        let engine = CoreEngine::with_base_dir(dir.path().to_path_buf()).expect("engine");
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![make_mod("ror2", "ror2-a", "1.0.0", &[], &[])],
        );
        let mut state = State::default();
        let gs = state.ensure_game("ror2");
        gs.mods.insert(
            "ror2-a".into(),
            make_installed("ror2", "ror2-a", "1.0.0", true, &[], &[]),
        );
        gs.mods.insert(
            "local-only".into(),
            make_installed("ror2", "local-only", "1.0.0", true, &[], &[]),
        );

        *engine.current_catalog.write().await = Some(cat);
        engine.state_store.save(&state).await.expect("save state");

        let exported = engine.export_loadout("ror2").await.expect("export loadout");
        assert_eq!(exported.included_count, 1);
        assert_eq!(exported.skipped_unlisted, 1);
        assert_eq!(
            decode_loadout(&exported.code).expect("decode").mod_ids,
            vec!["ror2-a"]
        );
    }

    #[test]
    fn plan_loadout_ignores_stale_installed_conflicts_for_updated_targets() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-a", "2.0.0", &[], &[]),
                make_mod("ror2", "ror2-b", "1.0.0", &[], &[]),
                make_mod("ror2", "ror2-extra", "1.0.0", &[], &[]),
            ],
        );
        let mut state = State::default();
        let gs = state.ensure_game("ror2");
        gs.mods.insert(
            "ror2-a".into(),
            make_installed(
                "ror2",
                "ror2-a",
                "1.0.0",
                true,
                &[],
                &["ror2-b", "ror2-extra"],
            ),
        );
        gs.mods.insert(
            "ror2-b".into(),
            make_installed("ror2", "ror2-b", "1.0.0", true, &[], &[]),
        );
        gs.mods.insert(
            "ror2-extra".into(),
            make_installed("ror2", "ror2-extra", "1.0.0", true, &[], &[]),
        );

        let code = LoadoutCode {
            game_id: "ror2".into(),
            mod_ids: vec!["ror2-a".into(), "ror2-b".into()],
        };

        // Upgrading ror2-a clears stale conflicts with both ror2-b (target) and ror2-extra (kept).
        let plan = plan_loadout(&code, &cat, &state, true);
        assert!(plan.internal_conflicts.is_empty());
        assert!(plan.disable.is_empty());
        assert_eq!(plan.update_and_enable.len(), 1);
        assert_eq!(plan.update_and_enable[0].mod_id, "ror2-a");
        assert_eq!(plan.update_and_enable[0].from_version, "1.0.0");
        assert_eq!(plan.update_and_enable[0].to_version, "2.0.0");
        assert!(plan.can_apply());

        // Non-target installed mod declaring a conflict with a target is still disabled.
        state.ensure_game("ror2").mods.insert(
            "local-conflict".into(),
            make_installed("ror2", "local-conflict", "1.0.0", true, &[], &["ror2-a"]),
        );
        let plan_with_extra_conflict = plan_loadout(&code, &cat, &state, true);
        assert!(plan_with_extra_conflict.internal_conflicts.is_empty());
        assert_eq!(
            plan_with_extra_conflict.disable,
            vec![LoadoutDisableItem {
                mod_id: "local-conflict".into(),
                reason: LoadoutDisableReason::ConflictsWith {
                    target_ids: vec!["ror2-a".into()],
                },
            }]
        );
        assert!(plan_with_extra_conflict.can_apply());
    }

    #[test]
    fn encode_and_decode_accept_exact_max_decompressed_bytes() {
        // Payload format: "g\n" (2 bytes) + N lines of "mXXXX\n" / last "mXXXX" (no trailing '\n').
        // Each 7-byte mod suffix + 1-byte '\n' = 8 bytes. 2 + 8191 * 8 + 6 = 65536 bytes exact.
        let mut mod_ids = Vec::with_capacity(8192);
        for i in 0..8191usize {
            mod_ids.push(format!("g-m{i:06}"));
        }
        mod_ids.push("g-z0000".to_string()); // "\nz0000" => 6 bytes; total = 1 + 8191*8 + 6 = 65535 -> add 1 char
        mod_ids.pop();
        mod_ids.push("g-z00000".to_string()); // "\nz00000" => 7 bytes; total = 1 + 8191*8 + 7 = 65536 == MAX_DECOMPRESSED_BYTES

        let encoded = encode_loadout("g", &mod_ids).expect("exact 64 KiB payload must encode");
        let decoded = decode_loadout(&encoded).expect("exact 64 KiB payload must decode");
        assert_eq!(decoded.game_id, "g");
        assert_eq!(decoded.mod_ids.len(), 8192);

        // One extra byte exceeds MAX_DECOMPRESSED_BYTES in encode_loadout.
        mod_ids.pop();
        mod_ids.push("g-z000000".to_string()); // 65537 bytes
        let err = encode_loadout("g", &mod_ids).expect_err("64 KiB + 1 byte must fail encode");
        assert!(matches!(err, AppError::InvalidInput(msg) if msg.contains("exceeds")));
    }

    #[test]
    fn decode_accepts_exact_max_encoded_chars() {
        // Build a valid RFC 1951 deflate stream padded with empty non-final stored blocks
        // so base64(4-byte CRC + stream) + "RAIN1-" (6 chars) == MAX_ENCODED_CHARS (131072).
        // 131072 - 6 = 131066 base64 chars -> 32766 * 3 + 1 = 98299 frame bytes -> 98295 deflate bytes.
        let payload = b"g\nmod"; // 5 bytes
        let final_block_len = 5 + payload.len(); // 10 bytes
        let empty_blocks = (98_295 - final_block_len) / 5; // 19657 empty 5-byte stored blocks
        let mut stream = Vec::with_capacity(98_295);
        for _ in 0..empty_blocks {
            stream.extend_from_slice(&[0x00, 0x00, 0x00, 0xff, 0xff]);
        }
        let len = payload.len() as u16;
        let nlen = !len;
        stream.push(0x01); // BFINAL=1, BTYPE=00 (stored)
        stream.extend_from_slice(&len.to_le_bytes());
        stream.extend_from_slice(&nlen.to_le_bytes());
        stream.extend_from_slice(payload);
        assert_eq!(stream.len(), 98_295);

        let exact = frame_raw(&stream, crc32fast::hash(&stream));
        assert_eq!(exact.len(), MAX_ENCODED_CHARS);

        let decoded = decode_loadout(&exact).expect("exact 128 KiB encoded code must decode");
        assert_eq!(decoded.game_id, "g");
        assert_eq!(decoded.mod_ids, vec!["g-mod"]);

        let mut too_long = exact;
        too_long.push('A');
        assert_eq!(too_long.len(), MAX_ENCODED_CHARS + 1);
        let err = decode_loadout(&too_long).expect_err("128 KiB + 1 char must fail");
        assert!(matches!(err, AppError::InvalidInput(msg) if msg.contains("maximum length")));
    }

    #[test]
    fn plan_loadout_keep_extra_diamond_and_multi_conflict_chain() {
        let cat = make_catalog(
            vec![make_game("ror2")],
            vec![
                make_mod("ror2", "ror2-t1", "1.0.0", &[], &["ror2-ca"]),
                make_mod("ror2", "ror2-t2", "1.0.0", &[], &["ror2-cb"]),
                make_mod("ror2", "ror2-ca", "1.0.0", &[], &["ror2-t1"]),
                make_mod("ror2", "ror2-cb", "1.0.0", &[], &["ror2-t2"]),
                make_mod("ror2", "ror2-left", "1.0.0", &["ror2-ca"], &[]),
                make_mod("ror2", "ror2-right", "1.0.0", &["ror2-cb"], &[]),
                make_mod("ror2", "ror2-mid", "1.0.0", &["ror2-ca", "ror2-cb"], &[]),
                make_mod(
                    "ror2",
                    "ror2-top",
                    "1.0.0",
                    &["ror2-left", "ror2-right", "ror2-mid"],
                    &[],
                ),
                make_mod("ror2", "ror2-safe", "1.0.0", &[], &[]),
            ],
        );
        let mut state = State::default();
        let gs = state.ensure_game("ror2");
        for (id, reqs, confs) in [
            ("ror2-ca", &[][..], &["ror2-t1"][..]),
            ("ror2-cb", &[][..], &["ror2-t2"][..]),
            ("ror2-left", &["ror2-ca"][..], &[][..]),
            ("ror2-right", &["ror2-cb"][..], &[][..]),
            ("ror2-mid", &["ror2-ca", "ror2-cb"][..], &[][..]),
            (
                "ror2-top",
                &["ror2-left", "ror2-right", "ror2-mid"][..],
                &[][..],
            ),
            ("ror2-safe", &[][..], &[][..]),
        ] {
            gs.mods.insert(
                id.into(),
                make_installed("ror2", id, "1.0.0", true, reqs, confs),
            );
        }

        let plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-t1".into(), "ror2-t2".into()],
            },
            &cat,
            &state,
            true,
        );
        assert!(plan.can_apply());
        assert_eq!(plan.total_steps(), 3); // 1 disable phase + 2 installs

        let pos = |id: &str| {
            plan.disable
                .iter()
                .position(|d| d.mod_id == id)
                .unwrap_or_else(|| panic!("{id} missing from disable list"))
        };
        assert!(plan.disable.iter().all(|d| d.mod_id != "ror2-safe"));
        assert_eq!(plan.disable.len(), 6);
        assert!(pos("ror2-top") < pos("ror2-left"));
        assert!(pos("ror2-top") < pos("ror2-right"));
        assert!(pos("ror2-top") < pos("ror2-mid"));
        assert!(pos("ror2-left") < pos("ror2-ca"));
        assert!(pos("ror2-right") < pos("ror2-cb"));
        assert!(pos("ror2-mid") < pos("ror2-ca"));
        assert!(pos("ror2-mid") < pos("ror2-cb"));

        let reason_of = |id: &str| &plan.disable[pos(id)].reason;
        assert_eq!(
            reason_of("ror2-top"),
            &LoadoutDisableReason::DependsOnConflicting {
                conflicting_mod_ids: vec!["ror2-ca".into(), "ror2-cb".into()],
            }
        );
        assert_eq!(
            reason_of("ror2-mid"),
            &LoadoutDisableReason::DependsOnConflicting {
                conflicting_mod_ids: vec!["ror2-ca".into(), "ror2-cb".into()],
            }
        );
        assert_eq!(
            reason_of("ror2-ca"),
            &LoadoutDisableReason::ConflictsWith {
                target_ids: vec!["ror2-t1".into()],
            }
        );
        assert_eq!(
            reason_of("ror2-cb"),
            &LoadoutDisableReason::ConflictsWith {
                target_ids: vec!["ror2-t2".into()],
            }
        );
    }

    #[test]
    fn plan_loadout_reports_both_unsupported_flags_without_quotes() {
        let mut both = make_mod("ror2", "ror2-both", "1.0.0", &[], &[]);
        both.install.install_type = "custom-v2".into();
        both.unsupported_strategy = true;
        both.min_app_version = Some("9.0.0".into());
        both.requires_app_update = true;

        let cat = make_catalog(vec![make_game("ror2")], vec![both]);
        let plan = plan_loadout(
            &LoadoutCode {
                game_id: "ror2".into(),
                mod_ids: vec!["ror2-both".into()],
            },
            &cat,
            &State::default(),
            true,
        );
        assert!(!plan.can_apply());
        assert_eq!(plan.unsupported_targets.len(), 1);
        let reason = &plan.unsupported_targets[0].reason;
        assert!(reason.contains("unsupported install strategy custom-v2"));
        assert!(!reason.contains('"'), "unexpected quotes in: {reason}");
        assert!(reason.contains("requires Rainstaller >= 9.0.0"));
    }

    #[test]
    fn looks_like_loadout_code_detects_prefix_whitespace_and_rejects_invalid() {
        assert!(looks_like_loadout_code("RAIN1-abc123"));
        assert!(looks_like_loadout_code("RAIN1-"));
        assert!(looks_like_loadout_code("  \r\n\tRAIN1-\n  abc \t 123\r\n"));
        assert!(looks_like_loadout_code("R A I N 1 - abc"));

        assert!(!looks_like_loadout_code(""));
        assert!(!looks_like_loadout_code("   \r\n\t  "));
        assert!(!looks_like_loadout_code("RAIN1"));
        assert!(!looks_like_loadout_code("rain1-abc123"));
        assert!(!looks_like_loadout_code("hello world"));
        assert!(!looks_like_loadout_code("https://example.com/RAIN1-abc"));
        assert!(!looks_like_loadout_code("RAIN1-abc✓"));

        let exact_max = format!(
            "{LOADOUT_PREFIX}{}",
            "A".repeat(MAX_ENCODED_CHARS - LOADOUT_PREFIX.len())
        );
        assert!(looks_like_loadout_code(&exact_max));
        let exact_max_with_ws = format!("  \n{exact_max}\r\n  ");
        assert!(looks_like_loadout_code(&exact_max_with_ws));

        let oversized = format!(
            "{LOADOUT_PREFIX}{}",
            "A".repeat(MAX_ENCODED_CHARS - LOADOUT_PREFIX.len() + 1)
        );
        assert!(!looks_like_loadout_code(&oversized));
    }
}
