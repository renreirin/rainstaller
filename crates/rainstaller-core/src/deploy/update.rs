use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
};

use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    catalog::{Catalog, Mod},
    error::{AppError, Result, map_io_error},
    state::{BackupEntry, DeployedFile, InstalledMod, ModStatus, normalize_path_key, now_rfc3339},
};

use super::{
    CoreEvent, DeployEngine, UpdateAllResult, cleanup_stages,
    fs_ops::{
        DeployTxn, FileSpec, ModSource, PlannedMod, alloc_snap_path, backups_dir,
        copy_file_atomic_sync, deploy_mod_files_blocking, disabled_mod_dir, disabled_root,
        hash_file_sync, is_regular_file, is_user_modified, join_rel_path,
        remove_files_with_snapshot_blocking, rename_same_volume_sync, validate_mod_id_segment,
    },
    graph::{
        build_install_plan, check_collisions, check_mod_conflicts, find_catalog_mod, sort_mods_topo,
    },
    run_blocking_cancellable,
};

impl DeployEngine {
    pub async fn update_mod(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<()> {
        validate_mod_id_segment(mod_id)?;
        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;
        self.update_mod_locked(cat, game_id, mod_id, &token, None)
            .await
    }

    pub(super) async fn update_mod_locked(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<()> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let existing = gs
            .mods
            .get(mod_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
            })?;

        let cm = find_catalog_mod(cat, game_id, mod_id)?;
        if cm.unsupported_strategy {
            return Err(AppError::Validation {
                message: format!(
                    "mod {:?} uses unsupported install strategy {:?}",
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

        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;
        self.ensure_game_not_running(&game_dir, game_id, &op_token)
            .await?;
        let now = now_rfc3339();

        if !existing.enabled {
            // Disabled mod: stage new archive + update manifest only (do not auto-install/enable new deps).
            let stage = StageDir::create_cancellable(
                game_dir.clone(),
                self.next_stage_op_id("update", mod_id),
                &op_token,
            )
            .await?;
            let extract_dir = stage.path().join("extract").join(mod_id);
            let staged = match self
                .download_and_extract(game_id, &cm, stage.path(), &extract_dir, &op_token)
                .await
            {
                Ok(files) => files,
                Err(err) => {
                    let _ = stage.cleanup_async().await;
                    self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                    return Err(err);
                }
            };

            let prev_by_key: HashMap<String, DeployedFile> = existing
                .files
                .iter()
                .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                .collect();
            let mut new_files: Vec<DeployedFile> = staged
                .into_iter()
                .map(|sf| {
                    let key = normalize_path_key(&sf.rel_path);
                    let has_backup = gs.backups.contains_key(&key);
                    let preserved_on_disable = prev_by_key
                        .get(&key)
                        .is_some_and(|p| sf.preserve && p.preserved_on_disable);
                    DeployedFile {
                        rel_path: sf.rel_path,
                        sha256: sf.sha256,
                        size: sf.size,
                        backed_up: has_backup,
                        preserve: sf.preserve,
                        preserved_on_disable,
                    }
                })
                .collect();

            let mod_disabled_dir = disabled_mod_dir(&game_dir, mod_id);
            let old_disabled_stash = stage.path().join("old-disabled");
            let new_disabled_stash = stage.path().join("new-disabled");
            let game_dir_swap = game_dir.clone();

            let swap_res = run_blocking_cancellable(&op_token, move |tok| {
                if tok.is_cancelled() {
                    return Err(AppError::Cancelled);
                }
                for f in &mut new_files {
                    if tok.is_cancelled() {
                        return Err(AppError::Cancelled);
                    }
                    if f.preserve && f.preserved_on_disable {
                        let dst = join_rel_path(&game_dir_swap, &f.rel_path)?;
                        if !is_regular_file(&dst)? {
                            f.preserved_on_disable = false;
                        }
                    }
                }
                let mut txn = DeployTxn::new();
                let had_old = mod_disabled_dir.exists();
                if had_old {
                    rename_same_volume_sync(&mod_disabled_dir, &old_disabled_stash)?;
                    let old_back = old_disabled_stash.clone();
                    let target_back = mod_disabled_dir.clone();
                    txn.push(move || {
                        let _ = rename_same_volume_sync(&old_back, &target_back);
                    });
                }
                if let Some(parent) = mod_disabled_dir.parent() {
                    fs::create_dir_all(parent).map_err(|e| map_io_error(e, parent))?;
                }
                if let Err(err) = rename_same_volume_sync(&extract_dir, &mod_disabled_dir) {
                    txn.rollback();
                    return Err(err);
                }
                let target_undo = mod_disabled_dir.clone();
                let new_stash = new_disabled_stash.clone();
                txn.push(move || {
                    let _ = rename_same_volume_sync(&target_undo, &new_stash);
                });
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                Ok((txn, new_files))
            })
            .await;

            let (txn, new_files) = match swap_res {
                Ok(t) => t,
                Err(err) => {
                    let _ = stage.cleanup_async().await;
                    self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
                    return Err(err);
                }
            };

            let game_id_upd = game_id.to_string();
            let mod_id_upd = mod_id.to_string();
            let cm_name = cm.name.clone();
            let cm_ver = cm.version.clone();
            let cm_role = cm.role.clone().unwrap_or_default();
            let cm_req = cm.requires.clone();
            let cm_conflicts = cm.conflicts.clone();
            let update_res =
                self.state_store
                    .update(move |cur| {
                        let cur_gs = cur.ensure_game(&game_id_upd);
                        let m = cur_gs.mods.get_mut(&mod_id_upd).ok_or_else(|| {
                            AppError::NotFound {
                                resource: "mod".into(),
                                message: format!(
                                    "mod {mod_id_upd:?} is not installed for game {game_id_upd:?}"
                                ),
                            }
                        })?;
                        m.name = cm_name;
                        m.version = cm_ver;
                        m.role = cm_role;
                        m.requires = cm_req;
                        m.conflicts = cm_conflicts;
                        m.files = new_files;
                        m.status = ModStatus::Ok;
                        m.updated_at = now;
                        Ok(())
                    })
                    .await;

            if let Err(err) = update_res {
                let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
                return Err(err);
            }

            txn.commit();
            let _ = stage.cleanup_async().await;
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
            self.emit_op(game_id, mod_id, "done", 100.0, "Update complete");
            return Ok(());
        }

        // Enabled mod update: resolve newly required missing/disabled deps and validate conflicts atomically.
        let topo_mods = build_install_plan(cat, game_id, mod_id)?;
        let dep_mods = &topo_mods[..topo_mods.len().saturating_sub(1)];
        let mut enabling_ids: Vec<String> = dep_mods
            .iter()
            .filter(|dep| !gs.mods.get(&dep.id).is_some_and(|m| m.enabled))
            .map(|dep| dep.id.clone())
            .collect();
        enabling_ids.push(cm.id.clone());
        let mut ignore_stale: HashSet<&str> = ignore_stale_installed
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default();
        ignore_stale.insert(mod_id);
        check_mod_conflicts(
            Some(cat),
            &gs,
            game_id,
            mod_id,
            &enabling_ids,
            Some(&ignore_stale),
        )?;

        let mut stages: Vec<StageDir> = Vec::new();
        let mut combined_plan: Vec<PlannedMod> = Vec::new();
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        ignore_mod_ids.insert(mod_id.to_string());
        let mut reenabled_ids: Vec<String> = Vec::new();

        for dep in dep_mods {
            match self
                .stage_mod_for_enable(
                    game_id,
                    &game_dir,
                    &gs,
                    dep,
                    "update-dep",
                    &op_token,
                    &mut stages,
                    &mut ignore_mod_ids,
                    &mut reenabled_ids,
                )
                .await
            {
                Ok(Some(planned)) => combined_plan.push(planned),
                Ok(None) => {}
                Err(err) => {
                    cleanup_stages(stages).await;
                    if !matches!(err, AppError::Cancelled) {
                        self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                    }
                    return Err(err);
                }
            }
        }

        // Stage the target mod's new version inside <GameDir>/.rainstaller/tmp/ before touching live files.
        let target_stage = match StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id("update", mod_id),
            &op_token,
        )
        .await
        {
            Ok(s) => s,
            Err(err) => {
                cleanup_stages(stages).await;
                return Err(err);
            }
        };
        let snap_dir = target_stage.path().join("snaps");
        let old_only_dir = target_stage.path().join("old-only");
        let extract_dir = target_stage.path().join("extract").join(mod_id);
        let staged = match self
            .download_and_extract(game_id, &cm, target_stage.path(), &extract_dir, &op_token)
            .await
        {
            Ok(files) => files,
            Err(err) => {
                let _ = target_stage.cleanup_async().await;
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };
        stages.push(target_stage);

        let new_specs: Vec<FileSpec> = staged
            .into_iter()
            .map(|sf| FileSpec {
                rel_path: sf.rel_path,
                sha256: sf.sha256,
                size: sf.size,
                preserve: sf.preserve,
            })
            .collect();
        let new_key_set: HashSet<String> = new_specs
            .iter()
            .map(|f| normalize_path_key(&f.rel_path))
            .collect();

        combined_plan.push(PlannedMod {
            id: mod_id.to_string(),
            name: cm.name.clone(),
            version: cm.version.clone(),
            role: cm.role.clone().unwrap_or_default(),
            requires: cm.requires.clone(),
            conflicts: cm.conflicts.clone(),
            files: new_specs,
            prev_files: HashMap::new(),
            is_reenable: true,
            existing: None,
            source: ModSource::Stage(extract_dir),
        });
        if let Err(err) = check_collisions(&gs, &combined_plan, &ignore_mod_ids) {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }
        let target_plan = combined_plan.pop().expect("target mod in plan");
        let dep_plan = combined_plan;

        self.emit_op(
            game_id,
            mod_id,
            "updating",
            50.0,
            format!("Updating {mod_id} to {}", cm.version),
        );

        let game_dir_bg = game_dir.clone();
        let gs_bg = gs.clone();
        let existing_files = existing.files.clone();
        let mod_id_owned = mod_id.to_string();
        let game_id_bg = game_id.to_string();
        let now_bg = now.clone();

        let block_res = run_blocking_cancellable(&op_token, move |tok| {
            let mut prev_files: HashMap<String, DeployedFile> = HashMap::new();
            let mut old_only_files: Vec<DeployedFile> = Vec::new();
            for f in &existing_files {
                if tok.is_cancelled() {
                    return Err(AppError::Cancelled);
                }
                let key = normalize_path_key(&f.rel_path);
                let mut pf = f.clone();
                pf.preserved_on_disable = false;
                if new_key_set.contains(&key) && f.preserve {
                    let dst = join_rel_path(&game_dir_bg, &f.rel_path)?;
                    if is_regular_file(&dst)? {
                        let (cur_sha, _) = hash_file_sync(&dst, &tok)?;
                        if is_user_modified(&cur_sha, &f.sha256, gs_bg.backups.get(&key)) {
                            pf.preserved_on_disable = true;
                        }
                    }
                }
                prev_files.insert(key.clone(), pf);
                if !new_key_set.contains(&key) {
                    old_only_files.push(f.clone());
                }
            }

            let dep_plan_keys: HashSet<String> = dep_plan
                .iter()
                .flat_map(|pm| pm.files.iter().map(|f| normalize_path_key(&f.rel_path)))
                .collect();

            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();

            // Snapshot-remove unbacked-up files handed off from v1 to a newly required dep
            // so deploying the dep does not record v1's file as a vanilla backup.
            for f in &old_only_files {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let key = normalize_path_key(&f.rel_path);
                if dep_plan_keys.contains(&key) && !gs_bg.backups.contains_key(&key) {
                    let dst = match join_rel_path(&game_dir_bg, &f.rel_path) {
                        Ok(p) => p,
                        Err(err) => {
                            txn.rollback();
                            return Err(err);
                        }
                    };
                    if matches!(is_regular_file(&dst), Ok(true)) {
                        let snap_path = match alloc_snap_path(&old_only_dir) {
                            Ok(p) => p,
                            Err(err) => {
                                txn.rollback();
                                return Err(err);
                            }
                        };
                        if let Err(err) = copy_file_atomic_sync(&dst, &snap_path, &tok) {
                            txn.rollback();
                            return Err(err);
                        }
                        if let Err(err) = fs::remove_file(&dst).map_err(|e| map_io_error(e, &dst)) {
                            let _ = fs::remove_file(&snap_path);
                            txn.rollback();
                            return Err(err);
                        }
                        let dst_undo = dst.clone();
                        let snap_undo = snap_path.clone();
                        txn.push(move || {
                            if let Some(parent) = dst_undo.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            let _ = rename_same_volume_sync(&snap_undo, &dst_undo);
                        });
                    }
                }
            }

            let mut dep_deployed_keys: HashSet<String> = HashSet::new();
            let mut deployed_dep_mods: Vec<InstalledMod> = Vec::with_capacity(dep_plan.len());
            for pm in dep_plan {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let dep_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &gs_bg.backups,
                    &mut pending_backups,
                    pm.is_reenable,
                    false,
                    &tok,
                ) {
                    Ok(files) => files,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                for df in &dep_files {
                    dep_deployed_keys.insert(normalize_path_key(&df.rel_path));
                }
                let installed_at = pm
                    .existing
                    .as_ref()
                    .filter(|m| !m.installed_at.is_empty())
                    .map(|m| m.installed_at.clone())
                    .unwrap_or_else(|| now_bg.clone());
                deployed_dep_mods.push(InstalledMod {
                    id: pm.id,
                    game_id: game_id_bg.clone(),
                    name: pm.name,
                    version: pm.version,
                    role: pm.role,
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: pm.requires,
                    conflicts: pm.conflicts,
                    installed_at,
                    updated_at: now_bg.clone(),
                    files: dep_files,
                });
            }

            let deployed_files = match deploy_mod_files_blocking(
                &mut txn,
                &game_dir_bg,
                &snap_dir,
                &target_plan.source,
                &target_plan.files,
                &prev_files,
                &gs_bg.backups,
                &mut pending_backups,
                true,
                true,
                &tok,
            ) {
                Ok(files) => files,
                Err(err) => {
                    txn.rollback();
                    return Err(err);
                }
            };

            old_only_files
                .retain(|f| !dep_deployed_keys.contains(&normalize_path_key(&f.rel_path)));
            let mut deleted_backup_keys = Vec::new();
            let mut deleted_backup_paths = Vec::new();
            if !old_only_files.is_empty() {
                let mut exclude_self = HashSet::new();
                exclude_self.insert(mod_id_owned);
                match remove_files_with_snapshot_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &old_only_dir,
                    &old_only_files,
                    &gs_bg,
                    &exclude_self,
                    false,
                    &tok,
                ) {
                    Ok(out) => {
                        deleted_backup_keys = out.deleted_backup_keys;
                        deleted_backup_paths = out.deleted_backup_paths;
                    }
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                }
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((
                txn,
                deployed_dep_mods,
                deployed_files,
                pending_backups,
                deleted_backup_keys,
                deleted_backup_paths,
            ))
        })
        .await;

        let (
            txn,
            deployed_dep_mods,
            deployed_files,
            pending_backups,
            deleted_backup_keys,
            deleted_backup_paths,
        ) = match block_res {
            Ok(v) => v,
            Err(err) => {
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 50.0, err.to_string());
                return Err(err);
            }
        };

        let game_id_upd = game_id.to_string();
        let mod_id_upd = mod_id.to_string();
        let cm_name = cm.name.clone();
        let cm_ver = cm.version.clone();
        let cm_role = cm.role.clone().unwrap_or_default();
        let cm_req = cm.requires.clone();
        let cm_conflicts = cm.conflicts.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                if !cur_gs.mods.contains_key(&mod_id_upd) {
                    return Err(AppError::NotFound {
                        resource: "mod".into(),
                        message: format!(
                            "mod {mod_id_upd:?} is not installed for game {game_id_upd:?}"
                        ),
                    });
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                let had_new_deps = !deployed_dep_mods.is_empty();
                for dep_mod in deployed_dep_mods {
                    cur_gs.mods.insert(dep_mod.id.clone(), dep_mod);
                }
                if had_new_deps {
                    cur_gs.vanilla_snapshot.clear();
                }
                let m = cur_gs
                    .mods
                    .get_mut(&mod_id_upd)
                    .expect("checked mod exists");
                m.name = cm_name;
                m.version = cm_ver;
                m.role = cm_role;
                m.requires = cm_req;
                m.conflicts = cm_conflicts;
                m.files = deployed_files;
                m.status = ModStatus::Ok;
                m.updated_at = now;
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 75.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for bak in deleted_backup_paths {
                let _ = fs::remove_file(&bak);
            }
            let _ = fs::remove_dir(backups_dir(&gd_cleanup));
            if !reenabled_ids.is_empty() {
                let dr = disabled_root(&gd_cleanup);
                for id in reenabled_ids {
                    let mod_dir = dr.join(id);
                    let _ = fs::remove_dir_all(&mod_dir);
                }
                let _ = fs::remove_dir(&dr);
            }
        })
        .await;

        cleanup_stages(stages).await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Update complete");
        Ok(())
    }

    pub async fn update_all(
        &self,
        cat: &Catalog,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<UpdateAllResult> {
        if token.is_cancelled() {
            return Ok(UpdateAllResult {
                updated: Vec::new(),
                failed: BTreeMap::new(),
                cancelled: true,
            });
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let cat_by_id: HashMap<String, &Mod> = cat
            .mods
            .iter()
            .filter(|m| m.game_id == game_id)
            .map(|m| (m.id.clone(), m))
            .collect();

        // Exact string inequality (NOT SemVer).
        let candidates: HashSet<String> = gs
            .mods
            .iter()
            .filter_map(|(id, installed)| {
                let cm = cat_by_id.get(id)?;
                if cm.version != installed.version {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect();

        let order = sort_mods_topo(&cat_by_id, &candidates)?;
        for id in &order {
            validate_mod_id_segment(id)?;
        }
        if !order.is_empty()
            && let Some(game_dir) = Self::existing_deployed_dir_async(&cfg, &gs, game_id).await?
        {
            self.ensure_game_not_running(&game_dir, game_id, &token)
                .await?;
        }
        let mut res = UpdateAllResult {
            updated: Vec::with_capacity(order.len()),
            failed: BTreeMap::new(),
            cancelled: false,
        };

        for id in order {
            if token.is_cancelled() {
                res.cancelled = true;
                return Ok(res);
            }
            match self
                .update_mod_locked(cat, game_id, &id, &token, None)
                .await
            {
                Ok(()) => res.updated.push(id),
                Err(AppError::Cancelled) => {
                    res.cancelled = true;
                    return Ok(res);
                }
                Err(err @ AppError::GameRunning { .. }) => return Err(err),
                Err(err) => {
                    res.failed.insert(id, err.to_string());
                }
            }
        }

        Ok(res)
    }
}
