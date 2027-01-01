use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::PathBuf,
};

use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    config::ConfigPatch,
    error::{AppError, Result, map_io_error},
    state::DeployedFile,
};

use super::{
    CoreEvent, DeployEngine,
    fs_ops::{
        DeployTxn, disabled_mod_dir, prune_empty_rainstaller_dirs,
        remove_files_with_snapshot_blocking, rename_same_volume_sync, same_path_cmp,
        validate_mod_id_segment,
    },
    graph::{collect_unshared_backup_keys, find_dependents},
    run_blocking_cancellable,
};

impl DeployEngine {
    pub async fn uninstall_mod(
        &self,
        game_id: &str,
        mod_id: &str,
        cascade: bool,
        remove_modified_configs: bool,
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

        if !gs.mods.contains_key(mod_id) {
            return Err(AppError::NotFound {
                resource: "mod".into(),
                message: format!("mod {mod_id:?} is not installed for game {game_id:?}"),
            });
        }

        let dependents = find_dependents(&gs, mod_id, false);
        if !dependents.is_empty() && !cascade {
            return Err(AppError::Dependents {
                mod_id: mod_id.to_string(),
                dependents,
            });
        }

        let mut order = dependents;
        order.push(mod_id.to_string());
        let order_set: HashSet<String> = order.iter().cloned().collect();

        let existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id).await?;
        if let Some(ref gd) = existing_dir {
            self.ensure_game_not_running(gd, game_id, &op_token).await?;
        }

        let stage = match &existing_dir {
            Some(gd) => Some(
                StageDir::create_cancellable(
                    gd.clone(),
                    self.next_stage_op_id("uninstall", mod_id),
                    &op_token,
                )
                .await?,
            ),
            None => None,
        };

        self.emit_op(
            game_id,
            mod_id,
            "uninstalling",
            0.0,
            format!("Uninstalling {mod_id}"),
        );

        let block_res = if let Some(ref gd) = existing_dir {
            let gd = gd.clone();
            let stage_path = stage
                .as_ref()
                .map(|s| s.path().to_path_buf())
                .unwrap_or_default();
            let gs_bg = gs.clone();
            let order_bg = order.clone();
            let order_set_bg = order_set.clone();
            Some(
                run_blocking_cancellable(&op_token, move |tok| {
                    let mut txn = DeployTxn::new();
                    let mut deleted_backup_keys = Vec::new();
                    let mut deleted_backup_paths = Vec::new();

                    for id in &order_bg {
                        if tok.is_cancelled() {
                            txn.rollback();
                            return Err(AppError::Cancelled);
                        }
                        let Some(m) = gs_bg.mods.get(id) else {
                            continue;
                        };
                        validate_mod_id_segment(id)?;

                        if m.enabled {
                            let snap_dir = stage_path.join("removed").join(id);
                            match remove_files_with_snapshot_blocking(
                                &mut txn,
                                &gd,
                                &snap_dir,
                                &m.files,
                                &gs_bg,
                                &order_set_bg,
                                remove_modified_configs,
                                &tok,
                            ) {
                                Ok(out) => {
                                    deleted_backup_keys.extend(out.deleted_backup_keys);
                                    deleted_backup_paths.extend(out.deleted_backup_paths);
                                }
                                Err(err) => {
                                    txn.rollback();
                                    return Err(err);
                                }
                            }
                        } else {
                            let mod_disabled_dir = disabled_mod_dir(&gd, id);
                            if mod_disabled_dir.exists() {
                                let dst_stash = stage_path.join("disabled-removed").join(id);
                                if let Some(parent) = dst_stash.parent() {
                                    fs::create_dir_all(parent)
                                        .map_err(|e| map_io_error(e, parent))?;
                                }
                                if let Err(err) =
                                    rename_same_volume_sync(&mod_disabled_dir, &dst_stash)
                                {
                                    txn.rollback();
                                    return Err(err);
                                }
                                let src_back = mod_disabled_dir;
                                let stash_back = dst_stash;
                                txn.push(move || {
                                    if let Some(parent) = src_back.parent() {
                                        let _ = fs::create_dir_all(parent);
                                    }
                                    let _ = rename_same_volume_sync(&stash_back, &src_back);
                                });
                            }

                            if remove_modified_configs {
                                let preserved: Vec<DeployedFile> = m
                                    .files
                                    .iter()
                                    .filter(|f| f.preserve && f.preserved_on_disable)
                                    .cloned()
                                    .collect();
                                if !preserved.is_empty() {
                                    let snap_dir = stage_path.join("preserved-removed").join(id);
                                    match remove_files_with_snapshot_blocking(
                                        &mut txn,
                                        &gd,
                                        &snap_dir,
                                        &preserved,
                                        &gs_bg,
                                        &order_set_bg,
                                        true,
                                        &tok,
                                    ) {
                                        Ok(out) => {
                                            deleted_backup_keys.extend(out.deleted_backup_keys);
                                            deleted_backup_paths.extend(out.deleted_backup_paths);
                                        }
                                        Err(err) => {
                                            txn.rollback();
                                            return Err(err);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if tok.is_cancelled() {
                        txn.rollback();
                        return Err(AppError::Cancelled);
                    }

                    Ok((txn, deleted_backup_keys, deleted_backup_paths))
                })
                .await,
            )
        } else {
            None
        };

        let (txn, deleted_backup_keys, deleted_backup_paths) = match block_res {
            Some(Ok(val)) => (Some(val.0), val.1, val.2),
            Some(Err(err)) => {
                if let Some(s) = stage {
                    let _ = s.cleanup_async().await;
                }
                self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                return Err(err);
            }
            None => (
                None,
                collect_unshared_backup_keys(&gs, &order, &order_set),
                Vec::new(),
            ),
        };

        let game_id_upd = game_id.to_string();
        let order_upd = order.clone();
        let order_set_upd = order_set.clone();
        let update_res = self
            .state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_upd);
                for id in &order_upd {
                    cur_gs.mods.remove(id);
                }
                for key in deleted_backup_keys {
                    cur_gs.backups.remove(&key);
                }
                cur_gs
                    .vanilla_snapshot
                    .retain(|id| !order_set_upd.contains(id));
                Ok(())
            })
            .await;

        if let Err(err) = update_res {
            if let Some(txn) = txn {
                let _ = tokio::task::spawn_blocking(move || txn.rollback()).await;
            }
            if let Some(s) = stage {
                let _ = s.cleanup_async().await;
            }
            self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
            return Err(err);
        }

        if let Some(txn) = txn {
            txn.commit();
        }
        if let Some(s) = stage {
            let _ = s.cleanup_async().await;
        }
        if let Some(gd) = existing_dir {
            let _ = tokio::task::spawn_blocking(move || {
                for bak in deleted_backup_paths {
                    let _ = fs::remove_file(&bak);
                }
                prune_empty_rainstaller_dirs(&gd);
            })
            .await;
        }

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Uninstall complete");
        Ok(order)
    }

    /// Sets the configured game folder override for `game_id`.
    /// Rejects switching when enabled mods exist and the existing deployed folder is still on disk.
    /// When the old folder is missing, clears tracked mods and backups and returns the cleared mod IDs.
    pub async fn set_game_folder(&self, game_id: &str, path: PathBuf) -> Result<Vec<String>> {
        if game_id.trim().is_empty() {
            return Err(AppError::InvalidInput("game id must not be empty".into()));
        }
        if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty()) {
            return Err(AppError::InvalidInput(
                "game folder path must not be empty".into(),
            ));
        }
        if !path.is_absolute() {
            return Err(AppError::InvalidInput(format!(
                "game folder path must be absolute: {}",
                path.display()
            )));
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let check_path = path.clone();
        let game_id_owned = game_id.to_string();
        tokio::task::spawn_blocking(move || {
            let meta = fs::metadata(&check_path).map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    AppError::GameExeMissing {
                        game_id: game_id_owned.clone(),
                        path: check_path.clone(),
                        executable: String::new(),
                    }
                } else {
                    map_io_error(err, &check_path)
                }
            })?;
            if !meta.is_dir() {
                return Err(AppError::GameExeMissing {
                    game_id: game_id_owned,
                    path: check_path,
                    executable: String::new(),
                });
            }
            Ok(())
        })
        .await??;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let differs_or_unset = gs
            .deployed_root
            .as_deref()
            .is_none_or(|prev| !same_path_cmp(prev, &path));
        let has_existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id)
            .await?
            .is_some();

        if Self::has_enabled_mods(&gs) && differs_or_unset && has_existing_dir {
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: gs.deployed_root.clone().unwrap_or_default(),
                target_root: path,
            });
        }

        let clear_orphans = differs_or_unset
            && !has_existing_dir
            && (!gs.mods.is_empty() || !gs.backups.is_empty());
        let cleared_mods: Vec<String> = if clear_orphans {
            gs.mods.keys().cloned().collect()
        } else {
            Vec::new()
        };

        let mut folders = BTreeMap::new();
        folders.insert(game_id.to_string(), Some(path.clone()));
        self.cfg_store
            .update(ConfigPatch {
                game_folders: Some(folders),
                ..ConfigPatch::default()
            })
            .await?;

        if clear_orphans || !Self::has_enabled_mods(&gs) {
            let gid = game_id.to_string();
            let p = path;
            self.state_store
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&gid);
                    if clear_orphans {
                        cur_gs.mods.clear();
                        cur_gs.backups.clear();
                    }
                    if differs_or_unset {
                        cur_gs.vanilla_snapshot.clear();
                    }
                    cur_gs.deployed_root = Some(p);
                    Ok(())
                })
                .await?;
        }

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        Ok(cleared_mods)
    }

    pub async fn reset_game_folder(&self, game_id: &str) -> Result<Vec<String>> {
        if game_id.trim().is_empty() {
            return Err(AppError::InvalidInput("game id must not be empty".into()));
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store.load().await?;
        let state = self.state_store.load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let has_existing_dir = Self::existing_deployed_dir_async(&cfg, &gs, game_id)
            .await?
            .is_some();

        if Self::has_enabled_mods(&gs) && has_existing_dir {
            let deployed = gs.deployed_root.unwrap_or_default();
            return Err(AppError::EnabledModsExist {
                game_id: game_id.to_string(),
                deployed_root: deployed,
                target_root: PathBuf::new(),
            });
        }

        let clear_orphans = !has_existing_dir && (!gs.mods.is_empty() || !gs.backups.is_empty());
        let cleared_mods: Vec<String> = if clear_orphans {
            gs.mods.keys().cloned().collect()
        } else {
            Vec::new()
        };

        let mut folders = BTreeMap::new();
        folders.insert(game_id.to_string(), None);
        self.cfg_store
            .update(ConfigPatch {
                game_folders: Some(folders),
                ..ConfigPatch::default()
            })
            .await?;

        let gid = game_id.to_string();
        self.state_store
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&gid);
                if clear_orphans {
                    cur_gs.mods.clear();
                    cur_gs.backups.clear();
                }
                cur_gs.vanilla_snapshot.clear();
                cur_gs.deployed_root = None;
                Ok(())
            })
            .await?;

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        Ok(cleared_mods)
    }
}
