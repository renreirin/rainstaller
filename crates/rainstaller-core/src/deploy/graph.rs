use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use crate::{
    catalog::{Catalog, Game, Mod},
    error::{AppError, Result},
    state::{GameState, normalize_path_key},
};

use super::fs_ops::PlannedMod;

pub(super) fn check_collisions(
    gs: &GameState,
    plan: &[PlannedMod],
    ignore_mod_ids: &HashSet<String>,
) -> Result<()> {
    let mut owners: HashMap<String, String> = HashMap::new();
    for (id, m) in &gs.mods {
        if !m.enabled || ignore_mod_ids.contains(id) {
            continue;
        }
        for f in &m.files {
            owners.insert(normalize_path_key(&f.rel_path), id.clone());
        }
    }

    for pm in plan {
        for f in &pm.files {
            let key = normalize_path_key(&f.rel_path);
            if let Some(owner) = owners.get(&key)
                && owner != &pm.id
            {
                return Err(AppError::Conflict {
                    mod_id: pm.id.clone(),
                    conflict_mod_id: owner.clone(),
                    path: f.rel_path.clone(),
                });
            }
            owners.insert(key, pm.id.clone());
        }
    }
    Ok(())
}

pub(super) fn check_mod_conflicts(
    cat: Option<&Catalog>,
    gs: &GameState,
    game_id: &str,
    target_mod_id: &str,
    enabling_ids: &[String],
    ignore_stale_installed: Option<&HashSet<&str>>,
) -> Result<()> {
    let mut adj: HashMap<&str, HashSet<&str>> = HashMap::new();
    if let Some(c) = cat {
        for m in c.mods.iter().filter(|m| m.game_id == game_id) {
            for cid in &m.conflicts {
                adj.entry(m.id.as_str()).or_default().insert(cid.as_str());
                adj.entry(cid.as_str()).or_default().insert(m.id.as_str());
            }
        }
    }
    for m in gs.mods.values() {
        if ignore_stale_installed.is_some_and(|set| set.contains(m.id.as_str())) {
            continue;
        }
        for cid in &m.conflicts {
            adj.entry(m.id.as_str()).or_default().insert(cid.as_str());
            adj.entry(cid.as_str()).or_default().insert(m.id.as_str());
        }
    }

    let mut active: HashSet<&str> = gs
        .mods
        .iter()
        .filter(|(_, m)| m.enabled)
        .map(|(id, _)| id.as_str())
        .collect();
    for id in enabling_ids {
        active.insert(id.as_str());
    }

    let mut conflicts_by_mod: BTreeMap<&str, HashSet<String>> = BTreeMap::new();
    for id in enabling_ids {
        if let Some(peers) = adj.get(id.as_str()) {
            for &peer in peers {
                if peer != id.as_str() && active.contains(peer) {
                    conflicts_by_mod
                        .entry(id.as_str())
                        .or_default()
                        .insert(peer.to_string());
                }
            }
        }
    }
    if !conflicts_by_mod.is_empty() {
        let (blamed_id, conflict_ids) = if conflicts_by_mod.contains_key(target_mod_id) {
            let all: HashSet<String> = conflicts_by_mod.into_values().flatten().collect();
            (target_mod_id.to_string(), all)
        } else {
            let (first_id, peers) = conflicts_by_mod.into_iter().next().unwrap();
            (first_id.to_string(), peers)
        };
        let mut sorted: Vec<String> = conflict_ids.into_iter().collect();
        sorted.sort();
        return Err(AppError::ModConflict {
            mod_id: blamed_id,
            conflict_ids: sorted,
        });
    }
    Ok(())
}

pub(super) fn build_install_plan(
    cat: &Catalog,
    game_id: &str,
    target_mod_id: &str,
) -> Result<Vec<Mod>> {
    let by_id: HashMap<&str, &Mod> = cat.mods.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut plan: Vec<Mod> = Vec::new();

    fn visit<'a>(
        id: &'a str,
        game_id: &str,
        by_id: &HashMap<&'a str, &'a Mod>,
        color: &mut HashMap<&'a str, u8>,
        plan: &mut Vec<Mod>,
    ) -> Result<()> {
        match color.get(id).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(AppError::Validation {
                    message: format!("cyclic dependency detected involving {id:?}"),
                    details: None,
                });
            }
            _ => {}
        }
        let m = by_id.get(id).copied().ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {id:?} not found in catalog"),
        })?;
        if m.game_id != game_id {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} belongs to game {:?}, not {:?}",
                    m.id, m.game_id, game_id
                ),
                details: None,
            });
        }
        if m.unsupported_strategy {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} uses unsupported install strategy {:?}",
                    m.id, m.install.install_type
                ),
                details: None,
            });
        }
        if m.requires_app_update {
            let min = m.min_app_version.as_deref().unwrap_or("a newer version");
            return Err(AppError::Validation {
                message: format!("mod {:?} requires Rainstaller >= {min}", m.id),
                details: None,
            });
        }
        color.insert(id, 1);
        for dep in &m.requires {
            visit(dep, game_id, by_id, color, plan)?;
        }
        color.insert(id, 2);
        plan.push(m.clone());
        Ok(())
    }

    visit(target_mod_id, game_id, &by_id, &mut color, &mut plan)?;
    Ok(plan)
}

pub(super) fn find_dependents(
    gs: &GameState,
    target_mod_id: &str,
    enabled_only: bool,
) -> Vec<String> {
    let mut rev: HashMap<&str, Vec<&str>> = HashMap::new();
    for (id, m) in &gs.mods {
        if enabled_only && !m.enabled {
            continue;
        }
        for dep in &m.requires {
            rev.entry(dep.as_str()).or_default().push(id.as_str());
        }
    }
    for deps in rev.values_mut() {
        deps.sort_unstable();
    }

    let mut visited: HashSet<&str> = HashSet::new();
    let mut order: Vec<String> = Vec::new();
    fn visit<'a>(
        id: &'a str,
        rev: &HashMap<&'a str, Vec<&'a str>>,
        visited: &mut HashSet<&'a str>,
        order: &mut Vec<String>,
    ) {
        if let Some(deps) = rev.get(id) {
            for &dep in deps {
                if visited.insert(dep) {
                    visit(dep, rev, visited, order);
                    order.push(dep.to_string());
                }
            }
        }
    }
    visited.insert(target_mod_id);
    visit(target_mod_id, &rev, &mut visited, &mut order);
    order
}

pub(super) fn find_transitive_deps_for_enable(
    gs: &GameState,
    target_mod_id: &str,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    struct EnableWalk<'a> {
        target: &'a str,
        gs: &'a GameState,
        visited: HashSet<&'a str>,
        missing_seen: HashSet<&'a str>,
        order: Vec<String>,
        disabled: Vec<String>,
        not_installed: Vec<String>,
    }

    impl<'a> EnableWalk<'a> {
        fn visit(&mut self, id: &'a str) {
            if self.visited.contains(id) {
                return;
            }
            let Some(m) = self.gs.mods.get(id) else {
                if self.missing_seen.insert(id) {
                    self.not_installed.push(id.to_string());
                }
                return;
            };
            self.visited.insert(id);
            for dep in &m.requires {
                self.visit(dep);
            }
            if !m.enabled {
                self.order.push(id.to_string());
                if id != self.target {
                    self.disabled.push(id.to_string());
                }
            }
        }
    }

    let mut walk = EnableWalk {
        target: target_mod_id,
        gs,
        visited: HashSet::new(),
        missing_seen: HashSet::new(),
        order: Vec::new(),
        disabled: Vec::new(),
        not_installed: Vec::new(),
    };
    walk.visit(target_mod_id);
    (walk.order, walk.disabled, walk.not_installed)
}

pub(super) fn sort_mods_topo(
    all_mods: &HashMap<String, &Mod>,
    candidates: &HashSet<String>,
) -> Result<Vec<String>> {
    let mut ids: Vec<&String> = candidates.iter().collect();
    ids.sort();

    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order: Vec<String> = Vec::with_capacity(candidates.len());

    fn visit<'a>(
        id: &'a str,
        all_mods: &'a HashMap<String, &Mod>,
        candidates: &HashSet<String>,
        color: &mut HashMap<&'a str, u8>,
        order: &mut Vec<String>,
    ) -> Result<()> {
        match color.get(id).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(AppError::Validation {
                    message: format!("cyclic dependency detected involving {id:?}"),
                    details: None,
                });
            }
            _ => {}
        }
        let Some(m) = all_mods.get(id) else {
            return Ok(());
        };
        color.insert(id, 1);
        let mut deps: Vec<&str> = m.requires.iter().map(String::as_str).collect();
        deps.sort_unstable();
        for dep in deps {
            visit(dep, all_mods, candidates, color, order)?;
        }
        color.insert(id, 2);
        if candidates.contains(id) {
            order.push(id.to_string());
        }
        Ok(())
    }

    for id in ids {
        visit(id.as_str(), all_mods, candidates, &mut color, &mut order)?;
    }
    Ok(order)
}

pub(super) fn sort_installed_mods_topo(
    gs: &GameState,
    candidates: &HashSet<String>,
) -> Vec<String> {
    let mut ids: Vec<&String> = candidates.iter().collect();
    ids.sort();

    let mut color: HashMap<&str, u8> = HashMap::new();
    let mut order: Vec<String> = Vec::with_capacity(candidates.len());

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

pub(super) fn detect_unmanaged_bepinex(game_dir: &Path, gs: &GameState) -> bool {
    for m in gs.mods.values() {
        if m.role.eq_ignore_ascii_case("framework") {
            return false;
        }
        if m.files
            .iter()
            .any(|f| normalize_path_key(&f.rel_path).starts_with("bepinex/"))
        {
            return false;
        }
    }
    let Ok(entries) = fs::read_dir(game_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type()
            && ft.is_dir()
            && entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("bepinex")
        {
            return true;
        }
    }
    false
}

pub(super) fn collect_unshared_backup_keys(
    gs: &GameState,
    order: &[String],
    exclude_mod_ids: &HashSet<String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut keys = Vec::new();
    for id in order {
        let Some(m) = gs.mods.get(id) else {
            continue;
        };
        for f in &m.files {
            let key = normalize_path_key(&f.rel_path);
            if gs.backups.contains_key(&key)
                && !other_enabled_owns(gs, exclude_mod_ids, &key)
                && seen.insert(key.clone())
            {
                keys.push(key);
            }
        }
    }
    keys
}

pub(super) fn other_enabled_owns(
    gs: &GameState,
    exclude_mod_ids: &HashSet<String>,
    key: &str,
) -> bool {
    gs.mods.iter().any(|(id, m)| {
        !exclude_mod_ids.contains(id)
            && m.enabled
            && m.files
                .iter()
                .any(|f| normalize_path_key(&f.rel_path) == key)
    })
}

pub(super) fn find_catalog_game<'a>(cat: &'a Catalog, game_id: &str) -> Result<&'a Game> {
    cat.games
        .iter()
        .find(|g| g.id == game_id)
        .ok_or_else(|| AppError::NotFound {
            resource: "game".into(),
            message: format!("game {game_id:?} not found in catalog"),
        })
}

pub(crate) fn find_catalog_mod(cat: &Catalog, game_id: &str, mod_id: &str) -> Result<Mod> {
    let m = cat
        .mods
        .iter()
        .find(|m| m.id == mod_id)
        .ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} not found in catalog"),
        })?;
    if m.game_id != game_id {
        return Err(AppError::Validation {
            message: format!(
                "mod {:?} belongs to game {:?}, not {:?}",
                m.id, m.game_id, game_id
            ),
            details: None,
        });
    }
    Ok(m.clone())
}
