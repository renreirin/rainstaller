use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    catalog::{Catalog, Mod},
    config::Config,
    error::{AppError, Result},
    state::{
        BackupEntry, DeployedFile, GameState, InstalledMod, ModStatus, normalize_path_key,
        now_rfc3339,
    },
};

use super::{
    CoreEvent, DeployEngine, InstallResult, cleanup_stages,
    fs_ops::{
        DeployTxn, DisabledFileCheck, FileSpec, ModSource, PlannedMod, backups_dir,
        check_disabled_files, deploy_mod_files_blocking, disabled_mod_dir, disabled_root,
        prune_empty_subtree, same_path_cmp, stash_mod_files_blocking, validate_mod_id_segment,
    },
    graph::{
        build_install_plan, check_collisions, check_mod_conflicts, collect_unshared_backup_keys,
        detect_unmanaged_bepinex, find_catalog_game, find_dependents,
        find_transitive_deps_for_enable, sort_installed_mods_topo,
    },
    run_blocking_cancellable,
};

impl DeployEngine {
    pub async fn install_mod(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<InstallResult> {
        validate_mod_id_segment(mod_id)?;
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;
        self.install_mod_locked(cat, game_id, mod_id, &token, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn stage_mod_for_enable(
        &self,
        game_id: &str,
        game_dir: &Path,
        gs: &GameState,
        cm: &Mod,
        stage_prefix: &str,
        op_token: &CancellationToken,
        stages: &mut Vec<StageDir>,
        ignore_mod_ids: &mut HashSet<String>,
        reenabled_ids: &mut Vec<String>,
    ) -> Result<Option<PlannedMod>> {
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        validate_mod_id_segment(&cm.id)?;

        let existing = gs.mods.get(&cm.id).cloned();
        if existing.as_ref().is_some_and(|m| m.enabled) {
            return Ok(None);
        }

        if let Some(ref ex) = existing {
            validate_mod_id_segment(&ex.id)?;
            let disabled_dir = disabled_mod_dir(game_dir, &ex.id);
            let ex_files = ex.files.clone();
            let gd_check = game_dir.to_path_buf();
            let dd_check = disabled_dir.clone();
            if matches!(
                run_blocking_cancellable(op_token, move |tok| {
                    check_disabled_files(&gd_check, &dd_check, &ex_files, &tok)
                })
                .await?,
                DisabledFileCheck::Complete
            ) {
                let specs = ex
                    .files
                    .iter()
                    .map(|f| FileSpec {
                        rel_path: f.rel_path.clone(),
                        sha256: f.sha256.clone(),
                        size: f.size,
                        preserve: f.preserve,
                    })
                    .collect();
                let prev_files = ex
                    .files
                    .iter()
                    .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                    .collect();
                ignore_mod_ids.insert(cm.id.clone());
                reenabled_ids.push(cm.id.clone());
                return Ok(Some(PlannedMod {
                    id: cm.id.clone(),
                    name: ex.name.clone(),
                    version: ex.version.clone(),
                    role: ex.role.clone(),
                    requires: ex.requires.clone(),
                    conflicts: cm.conflicts.clone(),
                    files: specs,
                    prev_files,
                    is_reenable: true,
                    existing: Some(ex.clone()),
                    source: ModSource::Disabled(disabled_dir),
                }));
            }
        }

        let stage_op_id = self.next_stage_op_id(stage_prefix, &cm.id);
        let stage =
            StageDir::create_cancellable(game_dir.to_path_buf(), stage_op_id, op_token).await?;
        let extract_dir = stage.path().join("extract").join(&cm.id);
        let staged = match self
            .download_and_extract(game_id, cm, stage.path(), &extract_dir, op_token)
            .await
        {
            Ok(files) => files,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                return Err(err);
            }
        };
        stages.push(stage);

        let specs = staged
            .into_iter()
            .map(|sf| FileSpec {
                rel_path: sf.rel_path,
                sha256: sf.sha256,
                size: sf.size,
                preserve: sf.preserve,
            })
            .collect();
        let prev_files = existing
            .as_ref()
            .map(|ex| {
                ex.files
                    .iter()
                    .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let is_reenable = existing.is_some();
        if is_reenable {
            reenabled_ids.push(cm.id.clone());
        }
        Ok(Some(PlannedMod {
            id: cm.id.clone(),
            name: cm.name.clone(),
            version: cm.version.clone(),
            role: cm.role.clone().unwrap_or_default(),
            requires: cm.requires.clone(),
            conflicts: cm.conflicts.clone(),
            files: specs,
            prev_files,
            is_reenable,
            existing,
            source: ModSource::Stage(extract_dir),
        }))
    }

    /// Assumes caller holds `_op_rw` (`try_acquire_op`) and `_game_guard` (`game_lock`).
    pub(super) async fn install_mod_locked(
        &self,
        cat: &Catalog,
        game_id: &str,
        mod_id: &str,
        token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<InstallResult> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let game = find_catalog_game(cat, game_id)?;
        let game_dir = self.resolve_game_dir(&cfg, &gs, game).await?;
        self.ensure_game_not_running(&game_dir, game_id, &op_token)
            .await?;

        if let Some(prev) = gs.deployed_root.as_deref()
            && Self::has_enabled_mods(&gs)
            && !same_path_cmp(prev, &game_dir)
        {
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: prev.to_path_buf(),
                target_root: game_dir,
            });
        }

        self.emit_op(game_id, mod_id, "resolving", 0.0, "Resolving dependencies");
        let topo_mods = match build_install_plan(cat, game_id, mod_id) {
            Ok(plan) => plan,
            Err(err) => {
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };
        let enabling_ids: Vec<String> = topo_mods
            .iter()
            .filter(|cm| !gs.mods.get(&cm.id).is_some_and(|m| m.enabled))
            .map(|cm| cm.id.clone())
            .collect();
        if let Err(err) = check_mod_conflicts(
            Some(cat),
            &gs,
            game_id,
            mod_id,
            &enabling_ids,
            ignore_stale_installed,
        ) {
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        let mut stages: Vec<StageDir> = Vec::new();
        let mut plan: Vec<PlannedMod> = Vec::new();
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        let mut reenabled_ids: Vec<String> = Vec::new();

        for cm in topo_mods {
            match self
                .stage_mod_for_enable(
                    game_id,
                    &game_dir,
                    &gs,
                    &cm,
                    "install",
                    &op_token,
                    &mut stages,
                    &mut ignore_mod_ids,
                    &mut reenabled_ids,
                )
                .await
            {
                Ok(Some(planned)) => plan.push(planned),
                Ok(None) => {}
                Err(err) => {
                    cleanup_stages(stages).await;
                    if !matches!(err, AppError::Cancelled) {
                        self.emit_op(game_id, &cm.id, "error", 0.0, err.to_string());
                    }
                    return Err(err);
                }
            }
        }

        if plan.is_empty() {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "done", 100.0, "Already installed");
            return Ok(InstallResult {
                installed: Vec::new(),
                notices: Vec::new(),
            });
        }

        if let Err(err) = check_collisions(&gs, &plan, &ignore_mod_ids) {
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        let snap_stage = match StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id("install-snap", mod_id),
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
        let snap_dir = snap_stage.path().join("snaps");
        stages.push(snap_stage);

        let needs_bepinex_check = plan
            .iter()
            .any(|pm| pm.role.eq_ignore_ascii_case("framework"));
        let fw_label = plan
            .iter()
            .find(|pm| pm.role.eq_ignore_ascii_case("framework"))
            .map(|pm| {
                if pm.name.is_empty() {
                    pm.id.clone()
                } else {
                    pm.name.clone()
                }
            })
            .unwrap_or_default();

        let game_dir_bg = game_dir.clone();
        let existing_backups = gs.backups.clone();
        let gs_for_detect = gs.clone();
        let game_id_owned = game_id.to_string();
        let now = now_rfc3339();
        let mod_count = plan.len();
        let plan_for_commit = plan;

        let commit_res = run_blocking_cancellable(&op_token, move |tok| {
            let mut notices = Vec::new();
            if needs_bepinex_check && detect_unmanaged_bepinex(&game_dir_bg, &gs_for_detect) {
                notices.push(format!(
                    "Detected pre-existing unmanaged BepInEx/ directory in {}. Existing conflicting files are backed up before {} is deployed.",
                    game_dir_bg.display(),
                    fw_label
                ));
            }

            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();
            let mut deployed_mods: Vec<InstalledMod> = Vec::with_capacity(mod_count);
            let mut installed_ids: Vec<String> = Vec::with_capacity(mod_count);

            for pm in plan_for_commit {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }

                let deployed_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &existing_backups,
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

                let installed_at = pm
                    .existing
                    .as_ref()
                    .filter(|m| !m.installed_at.is_empty())
                    .map(|m| m.installed_at.clone())
                    .unwrap_or_else(|| now.clone());

                deployed_mods.push(InstalledMod {
                    id: pm.id.clone(),
                    game_id: game_id_owned.clone(),
                    name: pm.name,
                    version: pm.version,
                    role: pm.role,
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: pm.requires,
                    conflicts: pm.conflicts,
                    installed_at,
                    updated_at: now.clone(),
                    files: deployed_files,
                });
                installed_ids.push(pm.id);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((txn, pending_backups, deployed_mods, installed_ids, notices))
        })
        .await;

        let (txn, pending_backups, deployed_mods, installed_ids, notices) = match commit_res {
            Ok(val) => val,
            Err(err) => {
                cleanup_stages(stages).await;
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let game_id_upd = game_id.to_string();
        let game_dir_upd = game_dir.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                cur_gs.deployed_root = Some(game_dir_upd);
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                for m in deployed_mods {
                    cur_gs.mods.insert(m.id.clone(), m);
                }
                cur_gs.vanilla_snapshot.clear();
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            cleanup_stages(stages).await;
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        if !reenabled_ids.is_empty() {
            let gd = game_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let dr = disabled_root(&gd);
                for id in reenabled_ids {
                    let mod_dir = dr.join(id);
                    let _ = fs::remove_dir_all(&mod_dir);
                }
                let _ = fs::remove_dir(&dr);
            })
            .await;
        }

        cleanup_stages(stages).await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Install complete");
        Ok(InstallResult {
            installed: installed_ids,
            notices,
        })
    }

    pub async fn disable_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let target = gs.mods.get(mod_id).ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
        })?;
        if !target.enabled {
            return Ok(Vec::new());
        }

        let dependents = find_dependents(&gs, mod_id, true);
        if !dependents.is_empty() && !cascade {
            return Err(AppError::Dependents {
                mod_id: mod_id.to_string(),
                dependents,
            });
        }

        let mut order = dependents;
        order.push(mod_id.to_string());
        self.disable_order_locked(
            game_id, mod_id, "disable", &cfg, &gs, order, None, &op_token,
        )
        .await
    }

    pub async fn disable_all_mods(
        &self,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let enabled_ids: HashSet<String> = gs
            .mods
            .iter()
            .filter(|(_, m)| m.enabled)
            .map(|(id, _)| id.clone())
            .collect();
        if enabled_ids.is_empty() {
            return Ok(Vec::new());
        }

        let topo = sort_installed_mods_topo(&gs, &enabled_ids);
        let mut reverse_order = topo.clone();
        reverse_order.reverse();

        self.disable_order_locked(
            game_id,
            game_id,
            "disable-all",
            &cfg,
            &gs,
            reverse_order,
            Some(topo),
            &token,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn disable_order_locked(
        &self,
        game_id: &str,
        op_label: &str,
        stage_prefix: &str,
        cfg: &Config,
        gs: &GameState,
        order: Vec<String>,
        save_vanilla_snapshot: Option<Vec<String>>,
        op_token: &CancellationToken,
    ) -> Result<Vec<String>> {
        let existing_dir = Self::existing_deployed_dir_async(cfg, gs, game_id).await?;
        let order_set: HashSet<String> = order.iter().cloned().collect();

        let Some(game_dir) = existing_dir else {
            let deleted_backup_keys = collect_unshared_backup_keys(gs, &order, &order_set);
            let game_id_upd = game_id.to_string();
            let order_upd = order.clone();
            let order_set_upd = order_set.clone();
            let clear_snap = save_vanilla_snapshot.is_some();
            self.state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&game_id_upd);
                    for id in &order_upd {
                        cur_gs.mods.remove(id);
                    }
                    for key in deleted_backup_keys {
                        cur_gs.backups.remove(&key);
                    }
                    if clear_snap {
                        cur_gs.vanilla_snapshot.clear();
                    } else {
                        cur_gs
                            .vanilla_snapshot
                            .retain(|id| !order_set_upd.contains(id));
                    }
                    Ok(())
                })
                .await?;
            self.emit(CoreEvent::StateChanged {
                game_id: game_id.to_string(),
            });
            self.emit_op(game_id, op_label, "done", 100.0, "Disable complete");
            return Ok(order);
        };
        self.ensure_game_not_running(&game_dir, game_id, op_token)
            .await?;

        let stage = StageDir::create_cancellable(
            game_dir.clone(),
            self.next_stage_op_id(stage_prefix, op_label),
            op_token,
        )
        .await?;

        self.emit_op(
            game_id,
            op_label,
            "disabling",
            0.0,
            format!("Disabling {op_label}"),
        );

        let game_dir_bg = game_dir.clone();
        let gs_bg = gs.clone();
        let order_bg = order.clone();

        let block_res = run_blocking_cancellable(op_token, move |tok| {
            let mut txn = DeployTxn::new();
            let mut updated_files_by_mod: HashMap<String, Vec<DeployedFile>> = HashMap::new();
            let mut deleted_backup_keys: Vec<String> = Vec::new();
            let mut deleted_backup_paths: Vec<PathBuf> = Vec::new();
            let dr = disabled_root(&game_dir_bg);

            for id in &order_bg {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let Some(m) = gs_bg.mods.get(id) else {
                    continue;
                };
                if !m.enabled {
                    continue;
                }
                validate_mod_id_segment(id)?;
                let mod_disabled_dir = dr.join(id);
                let outcome = match stash_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &dr,
                    &mod_disabled_dir,
                    m,
                    &gs_bg,
                    &order_set,
                    &tok,
                ) {
                    Ok(o) => o,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                updated_files_by_mod.insert(id.clone(), outcome.updated_files);
                deleted_backup_keys.extend(outcome.deleted_backup_keys);
                deleted_backup_paths.extend(outcome.deleted_backup_paths);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((
                txn,
                updated_files_by_mod,
                deleted_backup_keys,
                deleted_backup_paths,
            ))
        })
        .await;

        let (txn, updated_files_by_mod, deleted_backup_keys, deleted_backup_paths) = match block_res
        {
            Ok(v) => v,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let now = now_rfc3339();
        let game_id_upd = game_id.to_string();
        let order_upd = order.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                for id in &order_upd {
                    if let Some(files) = updated_files_by_mod.get(id) {
                        let m = cur_gs.mods.get_mut(id).ok_or_else(|| AppError::NotFound {
                            resource: "mod".into(),
                            message: format!(
                                "mod {id:?} is not installed for game {game_id_upd:?}"
                            ),
                        })?;
                        m.files = files.clone();
                        m.enabled = false;
                        m.status = ModStatus::Ok;
                        m.updated_at = now.clone();
                    }
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                if let Some(snapshot) = save_vanilla_snapshot {
                    cur_gs.vanilla_snapshot = snapshot;
                }
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            let _ = stage.cleanup_async().await;
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for bak in deleted_backup_paths {
                let _ = fs::remove_file(&bak);
            }
            let _ = fs::remove_dir(backups_dir(&gd_cleanup));
        })
        .await;

        let _ = stage.cleanup_async().await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, op_label, "done", 100.0, "Disable complete");
        Ok(order)
    }

    pub async fn enable_mod(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        mod_id: &str,
        enable_deps: bool,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let target = gs.mods.get(mod_id).ok_or_else(|| AppError::NotFound {
            resource: "mod".into(),
            message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
        })?;
        if target.enabled {
            return Ok(Vec::new());
        }

        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;
        self.ensure_game_not_running(&game_dir, game_id, &op_token)
            .await?;

        let (order, disabled_deps, not_installed) = find_transitive_deps_for_enable(&gs, mod_id);
        if !not_installed.is_empty() || (!disabled_deps.is_empty() && !enable_deps) {
            let mut missing_deps = not_installed.clone();
            missing_deps.extend(disabled_deps.clone());
            return Err(AppError::MissingDeps {
                mod_id: mod_id.to_string(),
                missing_deps,
                disabled_deps,
                not_installed,
            });
        }

        self.enable_order_locked(
            cat, game_id, mod_id, "enable", &gs, &game_dir, &order, &op_token, None,
        )
        .await
    }

    pub async fn restore_vanilla_snapshot(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        token: CancellationToken,
    ) -> Result<Vec<String>> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();

        let installed_snap: HashSet<String> = gs
            .vanilla_snapshot
            .iter()
            .filter(|id| gs.mods.contains_key(*id))
            .cloned()
            .collect();
        let to_enable: HashSet<String> = installed_snap
            .into_iter()
            .filter(|id| gs.mods.get(id).is_some_and(|m| !m.enabled))
            .collect();

        if to_enable.is_empty() {
            if !gs.vanilla_snapshot.is_empty() {
                let gid = game_id.to_string();
                self.state_store
                    .update(move |cur| {
                        cur.ensure_game(&gid).vanilla_snapshot.clear();
                        Ok(())
                    })
                    .await?;
                self.emit(CoreEvent::StateChanged {
                    game_id: game_id.to_string(),
                });
            }
            return Ok(Vec::new());
        }

        let mut expanded = to_enable.clone();
        let mut to_enable_sorted: Vec<String> = to_enable.iter().cloned().collect();
        to_enable_sorted.sort();
        for id in &to_enable_sorted {
            let (dep_order, _, not_installed) = find_transitive_deps_for_enable(&gs, id);
            if !not_installed.is_empty() {
                return Err(AppError::MissingDeps {
                    mod_id: id.clone(),
                    missing_deps: not_installed.clone(),
                    disabled_deps: Vec::new(),
                    not_installed,
                });
            }
            expanded.extend(dep_order);
        }

        let order = sort_installed_mods_topo(&gs, &expanded);
        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;
        self.ensure_game_not_running(&game_dir, game_id, &token)
            .await?;

        let res = self
            .enable_order_locked(
                cat,
                game_id,
                game_id,
                "restore-vanilla",
                &gs,
                &game_dir,
                &order,
                &token,
                None,
            )
            .await;

        if res.is_err() {
            // Clear snapshot if any enabled mod exists so UI state never drifts.
            let gid = game_id.to_string();
            let cleared = self
                .state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&gid);
                    if Self::has_enabled_mods(cur_gs) && !cur_gs.vanilla_snapshot.is_empty() {
                        cur_gs.vanilla_snapshot.clear();
                        Ok(true)
                    } else {
                        Ok(false)
                    }
                })
                .await
                .unwrap_or(false);
            if cleared {
                self.emit(CoreEvent::StateChanged {
                    game_id: game_id.to_string(),
                });
            }
        }

        res
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn enable_order_locked(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        op_label: &str,
        stage_prefix: &str,
        gs: &GameState,
        game_dir: &Path,
        order: &[String],
        op_token: &CancellationToken,
        ignore_stale_installed: Option<&HashSet<&str>>,
    ) -> Result<Vec<String>> {
        if let Some(c) = cat {
            for id in order {
                if let Some(cm) = c.mods.iter().find(|m| m.game_id == game_id && m.id == *id)
                    && cm.requires_app_update
                {
                    let min = cm.min_app_version.as_deref().unwrap_or("a newer version");
                    return Err(AppError::Validation {
                        message: format!("mod {:?} requires Rainstaller >= {min}", cm.id),
                        details: None,
                    });
                }
            }
        }
        if let Err(err) =
            check_mod_conflicts(cat, gs, game_id, op_label, order, ignore_stale_installed)
        {
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        let mut plan: Vec<PlannedMod> = Vec::with_capacity(order.len());
        let mut ignore_mod_ids: HashSet<String> = HashSet::new();
        for id in order {
            validate_mod_id_segment(id)?;
            let m = gs.mods.get(id).ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {id:?} is not installed for game {game_id:?}"),
            })?;
            let disabled_dir = disabled_mod_dir(game_dir, id);
            let files_check = m.files.clone();
            let gd_check = game_dir.to_path_buf();
            let dd_check = disabled_dir.clone();
            match run_blocking_cancellable(op_token, move |tok| {
                check_disabled_files(&gd_check, &dd_check, &files_check, &tok)
            })
            .await?
            {
                DisabledFileCheck::Complete => {}
                DisabledFileCheck::MissingPreservedConfig(rel) => {
                    return Err(AppError::NotFound {
                        resource: "payload".into(),
                        message: format!(
                            "preserved config {rel:?} for disabled mod {id:?} is missing from the game folder; run Repair to restore it"
                        ),
                    });
                }
                DisabledFileCheck::MissingPayload => {
                    return Err(AppError::NotFound {
                        resource: "payload".into(),
                        message: format!(
                            "disabled payload missing for mod {id:?}; run Repair to restore missing files"
                        ),
                    });
                }
            }
            let specs = m
                .files
                .iter()
                .map(|f| FileSpec {
                    rel_path: f.rel_path.clone(),
                    sha256: f.sha256.clone(),
                    size: f.size,
                    preserve: f.preserve,
                })
                .collect();
            let prev_files = m
                .files
                .iter()
                .map(|f| (normalize_path_key(&f.rel_path), f.clone()))
                .collect();
            ignore_mod_ids.insert(id.clone());
            plan.push(PlannedMod {
                id: id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                role: m.role.clone(),
                requires: m.requires.clone(),
                conflicts: m.conflicts.clone(),
                files: specs,
                prev_files,
                is_reenable: true,
                existing: Some(m.clone()),
                source: ModSource::Disabled(disabled_dir),
            });
        }

        if let Err(err) = check_collisions(gs, &plan, &ignore_mod_ids) {
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        let stage = StageDir::create_cancellable(
            game_dir.to_path_buf(),
            self.next_stage_op_id(stage_prefix, op_label),
            op_token,
        )
        .await?;
        let snap_dir = stage.path().join("snaps");

        self.emit_op(
            game_id,
            op_label,
            "enabling",
            0.0,
            format!("Enabling {op_label}"),
        );

        let game_dir_bg = game_dir.to_path_buf();
        let existing_backups = gs.backups.clone();
        let enabled_ids: Vec<String> = plan.iter().map(|p| p.id.clone()).collect();
        let block_res = run_blocking_cancellable(op_token, move |tok| {
            let mut txn = DeployTxn::new();
            let mut pending_backups: BTreeMap<String, BackupEntry> = BTreeMap::new();
            let mut updated_files: HashMap<String, Vec<DeployedFile>> = HashMap::new();

            for pm in plan {
                if tok.is_cancelled() {
                    txn.rollback();
                    return Err(AppError::Cancelled);
                }
                let deployed_files = match deploy_mod_files_blocking(
                    &mut txn,
                    &game_dir_bg,
                    &snap_dir,
                    &pm.source,
                    &pm.files,
                    &pm.prev_files,
                    &existing_backups,
                    &mut pending_backups,
                    true,
                    false,
                    &tok,
                ) {
                    Ok(files) => files,
                    Err(err) => {
                        txn.rollback();
                        return Err(err);
                    }
                };
                updated_files.insert(pm.id, deployed_files);
            }

            if tok.is_cancelled() {
                txn.rollback();
                return Err(AppError::Cancelled);
            }

            Ok((txn, pending_backups, updated_files))
        })
        .await;

        let (txn, pending_backups, updated_files) = match block_res {
            Ok(v) => v,
            Err(err) => {
                let _ = stage.cleanup_async().await;
                self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
                return Err(err);
            }
        };

        let now = now_rfc3339();
        let game_id_upd = game_id.to_string();
        let game_dir_upd = game_dir.to_path_buf();
        let enabled_ids_upd = enabled_ids.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                cur_gs.deployed_root = Some(game_dir_upd);
                for (k, entry) in pending_backups {
                    cur_gs.backups.insert(k, entry);
                }
                for id in &enabled_ids_upd {
                    let m = cur_gs.mods.get_mut(id).ok_or_else(|| AppError::NotFound {
                        resource: "mod".into(),
                        message: format!("mod {id:?} is not installed for game {game_id_upd:?}"),
                    })?;
                    if let Some(files) = updated_files.get(id) {
                        m.files = files.clone();
                    }
                    m.enabled = true;
                    m.status = ModStatus::Ok;
                    m.updated_at = now.clone();
                }
                cur_gs.vanilla_snapshot.clear();
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            let _ = stage.cleanup_async().await;
            self.emit_op(game_id, op_label, "error", 0.0, err.to_string());
            return Err(err);
        }

        txn.commit();

        let gd_cleanup = game_dir.to_path_buf();
        let ids_cleanup = enabled_ids.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let dr = disabled_root(&gd_cleanup);
            for id in ids_cleanup {
                let mod_dir = dr.join(id);
                prune_empty_subtree(&mod_dir);
            }
            let _ = fs::remove_dir(&dr);
        })
        .await;

        let _ = stage.cleanup_async().await;
        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, op_label, "done", 100.0, "Enable complete");
        Ok(enabled_ids)
    }
}
