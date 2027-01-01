use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use tokio_util::sync::CancellationToken;

use crate::{
    catalog::{Catalog, Mod},
    config::Config,
    error::{AppError, Result},
    loadout::LoadoutPlan,
    state::GameState,
};

use super::{
    CoreEvent, DeployEngine, LoadoutApplyResult,
    fs_ops::{same_path_cmp, validate_mod_id_segment},
    graph::find_catalog_game,
};

impl DeployEngine {
    fn emit_loadout_progress(
        &self,
        game_id: &str,
        step: usize,
        total: usize,
        mod_id: Option<&str>,
        stage: &str,
        message: impl Into<String>,
    ) {
        self.emit(CoreEvent::LoadoutProgress {
            game_id: game_id.to_string(),
            step,
            total,
            mod_id: mod_id.map(str::to_string),
            stage: stage.to_string(),
            message: message.into(),
        });
    }

    async fn clear_vanilla_snapshot_if_needed(&self, game_id: &str) -> Result<()> {
        let gid = game_id.to_string();
        let cleared = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&gid);
                if cur_gs.vanilla_snapshot.is_empty() {
                    Ok(false)
                } else {
                    cur_gs.vanilla_snapshot.clear();
                    Ok(true)
                }
            })
            .await?;
        if cleared {
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
        }
        Ok(())
    }

    pub async fn apply_loadout(
        &self,
        cat: &Catalog,
        plan: &LoadoutPlan,
        token: CancellationToken,
    ) -> Result<LoadoutApplyResult> {
        // Pre-flight blocker validation before touching locks, disk, or state.
        if !plan.game_in_catalog {
            return Err(AppError::NotFound {
                resource: "game".into(),
                message: format!("game {:?} not found in catalog", plan.game_id),
            });
        }
        if plan.target_mod_ids.is_empty() {
            return Err(AppError::Validation {
                message: "loadout contains no catalog mods for this game".into(),
                details: None,
            });
        }
        if let Some(pair) = plan.internal_conflicts.first() {
            return Err(AppError::ModConflict {
                mod_id: pair.mod_a.clone(),
                conflict_ids: vec![pair.mod_b.clone()],
            });
        }
        if !plan.unsupported_targets.is_empty() {
            let summary = plan
                .unsupported_targets
                .iter()
                .map(|u| format!("{}: {}", u.mod_id, u.reason))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(AppError::Validation {
                message: format!("loadout contains unsupported target mod(s): {summary}"),
                details: None,
            });
        }
        for id in &plan.target_mod_ids {
            validate_mod_id_segment(id)?;
        }
        for item in &plan.disable {
            validate_mod_id_segment(&item.mod_id)?;
        }
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(&plan.game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(&plan.game_id).cloned().unwrap_or_default();

        let game = find_catalog_game(cat, &plan.game_id)?;
        let game_dir = self.resolve_game_dir(&cfg, &gs, game).await?;
        self.ensure_game_not_running(&game_dir, &plan.game_id, &token)
            .await?;

        if let Some(prev) = gs.deployed_root.as_deref()
            && Self::has_enabled_mods(&gs)
            && !same_path_cmp(prev, &game_dir)
        {
            return Err(AppError::EnabledModsExist {
                game_id: plan.game_id.clone(),
                deployed_root: prev.to_path_buf(),
                target_root: game_dir,
            });
        }

        // Verify all target mods still exist and remain supported in the current catalog
        // before disabling any mods or mutating state.
        let cat_mods_by_id: HashMap<&str, &Mod> =
            cat.mods.iter().map(|m| (m.id.as_str(), m)).collect();
        let mut target_id_set: HashSet<&str> = HashSet::with_capacity(plan.target_mod_ids.len());
        let mut target_mods: Vec<&Mod> = Vec::with_capacity(plan.target_mod_ids.len());
        for id in &plan.target_mod_ids {
            if !target_id_set.insert(id.as_str()) {
                continue;
            }
            let cm =
                cat_mods_by_id
                    .get(id.as_str())
                    .copied()
                    .ok_or_else(|| AppError::NotFound {
                        resource: "mod".into(),
                        message: format!("mod {id:?} not found in catalog"),
                    })?;
            if cm.game_id != plan.game_id {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} belongs to game {:?}, not {:?}",
                        cm.id, cm.game_id, plan.game_id
                    ),
                    details: None,
                });
            }
            if cm.unsupported_strategy {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} uses unsupported install strategy {}",
                        cm.id, cm.install.install_type
                    ),
                    details: None,
                });
            }
            if cm.requires_app_update {
                let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
                return Err(AppError::Validation {
                    message: format!("mod {:?} requires Rainstaller >= {min}", cm.id),
                    details: None,
                });
            }
            target_mods.push(cm);
        }

        // Re-validate live catalog internal conflicts among targets before Phase (a) mutates state.
        let mut conflicts = crate::loadout::build_catalog_conflicts(cat, &plan.game_id);
        for cm in &target_mods {
            if let Some(peers) = conflicts.get(cm.id.as_str()) {
                let colliding: Vec<String> = peers
                    .iter()
                    .copied()
                    .filter(|peer| target_id_set.contains(peer))
                    .map(str::to_string)
                    .collect();
                if !colliding.is_empty() {
                    return Err(AppError::ModConflict {
                        mod_id: cm.id.clone(),
                        conflict_ids: colliding,
                    });
                }
            }
        }

        // Deduplicate disables preserving order, filtered to mods currently installed and enabled.
        let mut seen_disables: HashSet<&str> = HashSet::with_capacity(plan.disable.len());
        let disable_order: Vec<String> = plan
            .disable
            .iter()
            .filter(|item| {
                seen_disables.insert(item.mod_id.as_str())
                    && gs.mods.get(&item.mod_id).is_some_and(|m| m.enabled)
            })
            .map(|item| item.mod_id.clone())
            .collect();
        let disable_set: HashSet<&str> = disable_order.iter().map(String::as_str).collect();

        // Re-check currently enabled non-target extras not scheduled for disable against targets
        // so stale plans cannot fail mid-apply after Phase (a) already mutated state.
        crate::loadout::extend_installed_conflicts(&mut conflicts, &gs, &target_id_set);
        let mut enabled_kept_extras: Vec<&str> = gs
            .mods
            .iter()
            .filter(|(id, m)| {
                m.enabled
                    && !target_id_set.contains(id.as_str())
                    && !disable_set.contains(id.as_str())
            })
            .map(|(id, _)| id.as_str())
            .collect();
        enabled_kept_extras.sort_unstable();
        for extra_id in enabled_kept_extras {
            if let Some(peers) = conflicts.get(extra_id)
                && let Some(&target_id) = peers.iter().find(|peer| target_id_set.contains(**peer))
            {
                return Err(AppError::ModConflict {
                    mod_id: target_id.to_string(),
                    conflict_ids: vec![extra_id.to_string()],
                });
            }
        }

        if plan.change_count() == 0 {
            self.emit_loadout_progress(
                &plan.game_id,
                0,
                0,
                None,
                "done",
                "Loadout already matches",
            );
            return Ok(LoadoutApplyResult::default());
        }

        let pending_targets = target_mods
            .iter()
            .filter(|cm| match gs.mods.get(&cm.id) {
                None => true,
                Some(ex) => ex.version != cm.version || !ex.enabled,
            })
            .count();

        if disable_order.is_empty() && pending_targets == 0 {
            self.emit_loadout_progress(
                &plan.game_id,
                0,
                0,
                None,
                "done",
                "Loadout already matches",
            );
            return Ok(LoadoutApplyResult::default());
        }

        let total = usize::from(!disable_order.is_empty()) + pending_targets;
        let mut step = 0usize;
        let mut active_mod_id: Option<String> = None;
        let mut changed = false;
        let mut result = LoadoutApplyResult::default();

        let run_res = self
            .apply_loadout_steps(
                cat,
                plan,
                &cfg,
                &gs,
                &game_dir,
                disable_order,
                &target_mods,
                &target_id_set,
                total,
                &mut step,
                &mut active_mod_id,
                &mut changed,
                &mut result,
                &token,
            )
            .await;

        if changed {
            if run_res.is_ok() {
                self.clear_vanilla_snapshot_if_needed(&plan.game_id).await?;
            } else {
                let _ = self.clear_vanilla_snapshot_if_needed(&plan.game_id).await;
            }
        }

        match run_res {
            Ok(()) => {
                self.emit_loadout_progress(
                    &plan.game_id,
                    total,
                    total,
                    None,
                    "done",
                    "Loadout applied",
                );
                Ok(result)
            }
            Err(err) => {
                let stage = if matches!(err, AppError::Cancelled) {
                    "cancelled"
                } else {
                    "error"
                };
                self.emit_loadout_progress(
                    &plan.game_id,
                    step,
                    total,
                    active_mod_id.as_deref(),
                    stage,
                    err.to_string(),
                );
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_loadout_steps(
        &self,
        cat: &Catalog,
        plan: &LoadoutPlan,
        cfg: &Config,
        initial_gs: &GameState,
        game_dir: &Path,
        disable_order: Vec<String>,
        target_mods: &[&Mod],
        target_id_set: &HashSet<&str>,
        total: usize,
        step: &mut usize,
        active_mod_id: &mut Option<String>,
        changed: &mut bool,
        result: &mut LoadoutApplyResult,
        token: &CancellationToken,
    ) -> Result<()> {
        // Phase (a): disable scheduled mods in reverse topological order (never uninstall).
        if !disable_order.is_empty() {
            if token.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            *step += 1;
            *active_mod_id = None;
            self.emit_loadout_progress(
                &plan.game_id,
                *step,
                total,
                None,
                "disabling",
                format!("Disabling {} mod(s)", disable_order.len()),
            );
            let disabled = self
                .disable_order_locked(
                    &plan.game_id,
                    &plan.game_id,
                    "loadout-disable",
                    cfg,
                    initial_gs,
                    disable_order,
                    None,
                    token,
                )
                .await?;
            if !disabled.is_empty() {
                *changed = true;
                result.disabled = disabled;
            }
        }

        // Phase (b): walk target mods in topological dependency order, reloading state only after mutations.
        let mut cur_gs = if result.disabled.is_empty() {
            initial_gs.clone()
        } else {
            self.state_store
                .load()
                .await?
                .games
                .remove(&plan.game_id)
                .unwrap_or_default()
        };
        for &cm in target_mods {
            *active_mod_id = Some(cm.id.clone());
            if token.is_cancelled() {
                return Err(AppError::Cancelled);
            }

            match cur_gs.mods.get(&cm.id).cloned() {
                None => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "installing",
                        format!("Installing {}", cm.name),
                    );
                    let inst = self
                        .install_mod_locked(cat, &plan.game_id, &cm.id, token, Some(target_id_set))
                        .await?;
                    if !inst.installed.is_empty() {
                        *changed = true;
                    }
                    for id in inst.installed {
                        if !result.installed.contains(&id) {
                            result.installed.push(id);
                        }
                    }
                    result.notices.extend(inst.notices);
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();
                }
                Some(ex) if ex.version != cm.version => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "updating",
                        format!("Updating {} to {}", cm.name, cm.version),
                    );
                    self.update_mod_locked(cat, &plan.game_id, &cm.id, token, Some(target_id_set))
                        .await?;
                    *changed = true;
                    result.updated.push(cm.id.clone());
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();

                    // update_mod_locked updates a disabled mod's payload in place; enable it now.
                    if !ex.enabled {
                        self.enable_order_locked(
                            Some(cat),
                            &plan.game_id,
                            &cm.id,
                            "loadout-enable",
                            &cur_gs,
                            game_dir,
                            std::slice::from_ref(&cm.id),
                            token,
                            Some(target_id_set),
                        )
                        .await?;
                        cur_gs = self
                            .state_store
                            .load()
                            .await?
                            .games
                            .remove(&plan.game_id)
                            .unwrap_or_default();
                    }
                }
                Some(ex) if !ex.enabled => {
                    *step += 1;
                    self.emit_loadout_progress(
                        &plan.game_id,
                        *step,
                        total,
                        Some(&cm.id),
                        "enabling",
                        format!("Enabling {}", cm.name),
                    );
                    self.enable_order_locked(
                        Some(cat),
                        &plan.game_id,
                        &cm.id,
                        "loadout-enable",
                        &cur_gs,
                        game_dir,
                        std::slice::from_ref(&cm.id),
                        token,
                        Some(target_id_set),
                    )
                    .await?;
                    *changed = true;
                    result.enabled.push(cm.id.clone());
                    cur_gs = self
                        .state_store
                        .load()
                        .await?
                        .games
                        .remove(&plan.game_id)
                        .unwrap_or_default();
                }
                Some(_) => {}
            }
        }

        Ok(())
    }
}
