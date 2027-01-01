//! Fast reconciliation, deep SHA-256 verification, and direct-install repair.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    StageDir,
    catalog::Catalog,
    deploy::{
        CoreEvent, DeployEngine, disabled_mod_dir, find_catalog_mod, join_rel_path,
        run_blocking_cancellable, validate_mod_id_segment,
    },
    error::{AppError, Result, map_io_error},
    state::{DeployedFile, GameState, ModStatus, normalize_path_key, now_rfc3339},
};

/// Result returned by [`DeployEngine::verify_mod_integrity`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrupted: Vec<String>,
    pub missing_payload: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modified_configs: Vec<String>,
}

impl DeployEngine {
    /// Performs a fast metadata check (existence and size) across all non-preserved files
    /// (for enabled mods) or `.rainstaller/disabled/<mod-id>/` payloads (for disabled mods).
    /// Persists `state.json` only when at least one mod's status changes.
    pub async fn reconcile_game(&self, game_id: &str) -> Result<GameState> {
        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store().load().await?;
        let state = self.state_store().load().await?;
        let mut gs = state.games.get(game_id).cloned().unwrap_or_default();

        let game_dir: Option<PathBuf> = gs
            .deployed_root
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                cfg.game_folders
                    .get(game_id)
                    .filter(|p| !p.as_os_str().is_empty())
            })
            .cloned();
        if gs.mods.is_empty() && game_dir.is_none() {
            return Ok(gs);
        }

        let (gs, updates) = tokio::task::spawn_blocking(move || {
            let mut updates: Vec<(String, ModStatus)> = Vec::new();
            let game_dir_exists = game_dir.as_deref().is_some_and(|p| p.is_dir());
            if game_dir_exists && let Some(gd) = game_dir.as_deref() {
                crate::remove_empty_tmp_dir(gd);
            }

            for (id, m) in &mut gs.mods {
                let new_status = if m.enabled {
                    let mut ok = true;
                    for f in &m.files {
                        if f.preserve {
                            continue;
                        }
                        let Some(gd) = game_dir.as_deref() else {
                            ok = false;
                            break;
                        };
                        let Ok(dst_path) = join_rel_path(gd, &f.rel_path) else {
                            ok = false;
                            break;
                        };
                        let valid = fs::metadata(&dst_path)
                            .is_ok_and(|meta| meta.is_file() && meta.len() == f.size);
                        if !valid {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        ModStatus::Ok
                    } else {
                        ModStatus::Drifted
                    }
                } else if !game_dir_exists || validate_mod_id_segment(&m.id).is_err() {
                    ModStatus::MissingPayload
                } else {
                    let gd = game_dir.as_deref().expect("game_dir checked above");
                    let disabled_dir = disabled_mod_dir(gd, &m.id);
                    let mut ok = true;
                    for f in &m.files {
                        if f.preserve && f.preserved_on_disable {
                            let Ok(dst_path) = join_rel_path(gd, &f.rel_path) else {
                                ok = false;
                                break;
                            };
                            if !fs::metadata(&dst_path).is_ok_and(|meta| meta.is_file()) {
                                ok = false;
                                break;
                            }
                            continue;
                        }
                        let Ok(payload_path) = join_rel_path(&disabled_dir, &f.rel_path) else {
                            ok = false;
                            break;
                        };
                        let valid = fs::metadata(&payload_path)
                            .is_ok_and(|meta| meta.is_file() && meta.len() == f.size);
                        if !valid {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        ModStatus::Ok
                    } else {
                        ModStatus::MissingPayload
                    }
                };

                if m.status != new_status {
                    updates.push((id.clone(), new_status));
                    m.status = new_status;
                }
            }

            (gs, updates)
        })
        .await?;

        if !updates.is_empty() {
            let game_id_owned = game_id.to_string();
            self.state_store()
                .update(move |cur| {
                    let cur_gs = cur.ensure_game(&game_id_owned);
                    for (id, status) in updates {
                        if let Some(cur_mod) = cur_gs.mods.get_mut(&id) {
                            cur_mod.status = status;
                        }
                    }
                    Ok(())
                })
                .await?;
        }

        Ok(gs)
    }

    /// Computes full SHA-256 hashes for an installed mod's deployed or disabled payload files,
    /// reporting user-modified preserved configs separately without failing `ok`.
    pub async fn verify_mod_integrity(
        &self,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<VerifyResult> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store().load().await?;
        let state = self.state_store().load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let m = gs
            .mods
            .get(mod_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("Mod {mod_id:?} is not installed for game {game_id:?}"),
            })?;
        validate_mod_id_segment(&m.id)?;

        let game_dir: Option<PathBuf> = gs
            .deployed_root
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                cfg.game_folders
                    .get(game_id)
                    .filter(|p| !p.as_os_str().is_empty())
            })
            .cloned();

        run_blocking_cancellable(&token, move |tok| {
            let mut res = VerifyResult::default();
            let mut corrupted_seen: HashSet<String> = HashSet::new();
            let mut add_corrupted = |rel: &str| {
                let key = normalize_path_key(rel);
                if corrupted_seen.insert(key) {
                    res.corrupted.push(rel.to_string());
                }
            };

            let disabled_dir = game_dir.as_deref().map(|gd| disabled_mod_dir(gd, &m.id));

            for f in &m.files {
                if tok.is_cancelled() {
                    return Err(AppError::Cancelled);
                }

                if m.enabled {
                    let Some(gd) = game_dir.as_deref() else {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    let dst_path = join_rel_path(gd, &f.rel_path)?;
                    let Ok(meta) = fs::metadata(&dst_path) else {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    if !meta.is_file() {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    }
                    if meta.len() != f.size {
                        if f.preserve {
                            res.modified_configs.push(f.rel_path.clone());
                        } else {
                            add_corrupted(&f.rel_path);
                        }
                        continue;
                    }
                    match Self::hash_file(&dst_path, &tok) {
                        Ok((cur_sha, _)) => {
                            if !cur_sha.eq_ignore_ascii_case(&f.sha256) {
                                if f.preserve {
                                    res.modified_configs.push(f.rel_path.clone());
                                } else {
                                    add_corrupted(&f.rel_path);
                                }
                            }
                        }
                        Err(AppError::Cancelled) => return Err(AppError::Cancelled),
                        Err(_) => add_corrupted(&f.rel_path),
                    }
                } else if f.preserve && f.preserved_on_disable {
                    let Some(gd) = game_dir.as_deref() else {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    let dst_path = join_rel_path(gd, &f.rel_path)?;
                    let Ok(meta) = fs::metadata(&dst_path) else {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    if !meta.is_file() {
                        res.missing.push(f.rel_path.clone());
                        continue;
                    }
                    if meta.len() != f.size {
                        res.modified_configs.push(f.rel_path.clone());
                    } else {
                        match Self::hash_file(&dst_path, &tok) {
                            Ok((cur_sha, _)) => {
                                if !cur_sha.eq_ignore_ascii_case(&f.sha256) {
                                    res.modified_configs.push(f.rel_path.clone());
                                }
                            }
                            Err(AppError::Cancelled) => return Err(AppError::Cancelled),
                            Err(_) => {}
                        }
                    }
                } else {
                    let Some(dd) = disabled_dir.as_deref() else {
                        res.missing_payload = true;
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    let payload_path = join_rel_path(dd, &f.rel_path)?;
                    let Ok(meta) = fs::metadata(&payload_path) else {
                        res.missing_payload = true;
                        res.missing.push(f.rel_path.clone());
                        continue;
                    };
                    if !meta.is_file() {
                        res.missing_payload = true;
                        res.missing.push(f.rel_path.clone());
                        continue;
                    }
                    if meta.len() != f.size {
                        res.missing_payload = true;
                        add_corrupted(&f.rel_path);
                        continue;
                    }
                    match Self::hash_file(&payload_path, &tok) {
                        Ok((cur_sha, _)) => {
                            if !cur_sha.eq_ignore_ascii_case(&f.sha256) {
                                res.missing_payload = true;
                                add_corrupted(&f.rel_path);
                            }
                        }
                        Err(AppError::Cancelled) => return Err(AppError::Cancelled),
                        Err(_) => {
                            res.missing_payload = true;
                            add_corrupted(&f.rel_path);
                        }
                    }
                }
            }

            res.ok = !res.missing_payload && res.missing.is_empty() && res.corrupted.is_empty();
            Ok(res)
        })
        .await
    }

    /// Re-downloads missing or corrupted files for a single mod into `<GameDir>/.rainstaller/tmp/`
    /// and atomically replaces only the damaged files without overwriting existing preserved configs.
    pub async fn repair_mod(
        &self,
        cat: Option<&Catalog>,
        game_id: &str,
        mod_id: &str,
        token: CancellationToken,
    ) -> Result<()> {
        validate_mod_id_segment(mod_id)?;
        let (op_token, _op_guard) = self.register_active_op(mod_id, &token);
        if op_token.is_cancelled() {
            return Err(AppError::Cancelled);
        }

        let _op_rw = self.try_acquire_op()?;
        let _game_guard = self.game_lock(game_id).await;

        let cfg = self.cfg_store().load().await?;
        let state = self.state_store().load().await?;
        let gs = state.games.get(game_id).cloned().unwrap_or_default();
        let m = gs
            .mods
            .get(mod_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound {
                resource: "mod".into(),
                message: format!("Mod {mod_id:?} is not installed for game {game_id:?}"),
            })?;
        validate_mod_id_segment(&m.id)?;

        let game_dir = Self::resolve_deployed_game_dir_async(&cfg, &gs, game_id).await?;
        self.ensure_game_not_running(&game_dir, game_id, &op_token)
            .await?;

        let game_dir_inspect = game_dir.clone();
        let m_inspect = m.clone();
        let (needs_repair, cleared_preserved): (Vec<DeployedFile>, HashSet<String>) =
            run_blocking_cancellable(&op_token, move |tok| {
                let mut damaged = Vec::new();
                let mut cleared = HashSet::new();
                let disabled_dir = disabled_mod_dir(&game_dir_inspect, &m_inspect.id);

                for f in &m_inspect.files {
                    if tok.is_cancelled() {
                        return Err(AppError::Cancelled);
                    }
                    if !m_inspect.enabled && f.preserve && f.preserved_on_disable {
                        let dst = join_rel_path(&game_dir_inspect, &f.rel_path)?;
                        let exists = match fs::metadata(&dst) {
                            Ok(meta) => meta.is_file(),
                            Err(err) if err.kind() == io::ErrorKind::NotFound => false,
                            Err(err) => return Err(map_io_error(err, &dst)),
                        };
                        if !exists {
                            damaged.push(f.clone());
                            cleared.insert(normalize_path_key(&f.rel_path));
                        }
                        continue;
                    }
                    let dst = if m_inspect.enabled {
                        join_rel_path(&game_dir_inspect, &f.rel_path)?
                    } else {
                        join_rel_path(&disabled_dir, &f.rel_path)?
                    };

                    let meta = match fs::metadata(&dst) {
                        Ok(meta) if meta.is_file() => Some(meta),
                        Ok(_) => None,
                        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                        Err(err) => return Err(map_io_error(err, &dst)),
                    };

                    if m_inspect.enabled && f.preserve && meta.is_some() {
                        // Never overwrite an existing preserved config file during repair.
                        continue;
                    }

                    let Some(meta) = meta else {
                        damaged.push(f.clone());
                        continue;
                    };

                    if meta.len() != f.size {
                        damaged.push(f.clone());
                        continue;
                    }

                    match Self::hash_file(&dst, &tok) {
                        Ok((cur_sha, _)) => {
                            if !cur_sha.eq_ignore_ascii_case(&f.sha256) {
                                damaged.push(f.clone());
                            }
                        }
                        Err(AppError::Cancelled) => return Err(AppError::Cancelled),
                        Err(_) => damaged.push(f.clone()),
                    }
                }

                Ok((damaged, cleared))
            })
            .await?;

        if !needs_repair.is_empty() {
            let cat = cat.ok_or_else(|| AppError::NotFound {
                resource: "catalog".into(),
                message: format!(
                    "No catalog provided to re-download files for {mod_id:?} ({})",
                    m.version
                ),
            })?;
            let cm = find_catalog_mod(cat, game_id, mod_id)?;
            if cm.version != m.version {
                return Err(AppError::NotFound {
                    resource: "mod".into(),
                    message: format!(
                        "Installed version of {mod_id:?} is {}, but catalog serves {}",
                        m.version, cm.version
                    ),
                });
            }
            if cm.unsupported_strategy {
                return Err(AppError::Validation {
                    message: format!(
                        "mod {:?} uses unsupported install strategy {:?}",
                        cm.id, cm.install.install_type
                    ),
                    details: None,
                });
            }

            let op_id = self.next_stage_op_id("repair", mod_id);
            let stage = StageDir::create_cancellable(game_dir.clone(), op_id, &op_token).await?;
            let extract_dir = stage.path().join("extract");

            let staged = match self
                .download_and_extract(game_id, &cm, stage.path(), &extract_dir, &op_token)
                .await
            {
                Ok(staged) => staged,
                Err(err) => {
                    let _ = stage.cleanup_async().await;
                    if !matches!(err, AppError::Cancelled) {
                        self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                    }
                    return Err(err);
                }
            };

            let game_dir_rep = game_dir.clone();
            let game_id_rep = game_id.to_string();
            let mod_id_rep = m.id.clone();
            let m_enabled = m.enabled;
            let total = needs_repair.len();
            let emitter = self.clone();
            let replace_res = run_blocking_cancellable(&op_token, move |tok| {
                let mut by_key = HashMap::with_capacity(staged.len());
                for sf in staged {
                    by_key.insert(normalize_path_key(&sf.rel_path), sf);
                }

                let disabled_dir = disabled_mod_dir(&game_dir_rep, &mod_id_rep);
                for (i, f) in needs_repair.iter().enumerate() {
                    if tok.is_cancelled() {
                        return Err(AppError::Cancelled);
                    }
                    let key = normalize_path_key(&f.rel_path);
                    let sf = by_key.get(&key).ok_or_else(|| AppError::NotFound {
                        resource: "payload".into(),
                        message: format!("re-downloaded payload missing file {:?}", f.rel_path),
                    })?;
                    if !sf.sha256.eq_ignore_ascii_case(&f.sha256) {
                        return Err(AppError::Sha256Mismatch {
                            mod_id: mod_id_rep.clone(),
                            expected: f.sha256.clone(),
                            actual: sf.sha256.clone(),
                        });
                    }

                    let src = join_rel_path(&extract_dir, &sf.rel_path)?;
                    let dst = if m_enabled {
                        join_rel_path(&game_dir_rep, &f.rel_path)?
                    } else {
                        join_rel_path(&disabled_dir, &f.rel_path)?
                    };

                    if m_enabled
                        && f.preserve
                        && fs::metadata(&dst).is_ok_and(|meta| meta.is_file())
                    {
                        continue;
                    }

                    if let Some(parent) = dst.parent() {
                        fs::create_dir_all(parent).map_err(|err| map_io_error(err, parent))?;
                    }

                    let pct = (i as f64) * 100.0 / (total as f64);
                    emitter.emit_op(
                        &game_id_rep,
                        &mod_id_rep,
                        "repairing",
                        pct,
                        format!("Repairing {}", f.rel_path),
                    );
                    Self::rename_same_volume(&src, &dst)?;
                }

                Ok(())
            })
            .await;

            let _ = stage.cleanup_async().await;
            if let Err(err) = replace_res {
                if !matches!(err, AppError::Cancelled) {
                    self.emit_op(game_id, mod_id, "error", 0.0, err.to_string());
                }
                return Err(err);
            }
        }

        let now = now_rfc3339();
        let game_id_owned = game_id.to_string();
        let mod_id_owned = mod_id.to_string();
        self.state_store()
            .update(move |cur| {
                let cur_gs = cur.ensure_game(&game_id_owned);
                if let Some(cur_mod) = cur_gs.mods.get_mut(&mod_id_owned) {
                    if !cleared_preserved.is_empty() {
                        for f in &mut cur_mod.files {
                            if cleared_preserved.contains(&normalize_path_key(&f.rel_path)) {
                                f.preserved_on_disable = false;
                            }
                        }
                    }
                    cur_mod.status = ModStatus::Ok;
                    cur_mod.updated_at = now;
                }
                Ok(())
            })
            .await?;

        self.emit(CoreEvent::StateChanged {
            game_id: game_id.to_string(),
        });
        self.emit_op(game_id, mod_id, "done", 100.0, "Repair complete");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Game, GameDetect, Mod, ModDownload, ModInstall},
        config::{Config, ConfigStore, USER_AGENT},
        deploy::{CoreEvent, disabled_mod_dir},
        download::Downloader,
        state::{ModStatus, StateStore},
        steam::SteamDetector,
    };
    use sha2::{Digest, Sha256};
    use std::{
        collections::HashMap, fs, io::Write, net::SocketAddr, path::Path, sync::Arc, time::Duration,
    };
    use tempfile::TempDir;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::broadcast,
    };
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    const GAME_ID: &str = "ror2";
    const GAME_EXE: &str = "Risk of Rain 2.exe";

    fn sha256_hex(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        hex::encode(h.finalize())
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                writer.start_file(*name, opts).expect("start zip entry");
                writer.write_all(data).expect("write zip entry");
            }
            writer.finish().expect("finish zip");
        }
        buf.into_inner()
    }

    struct TestServer {
        addr: SocketAddr,
        handle: tokio::task::JoinHandle<()>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.handle.abort();
        }
    }

    async fn start_server(routes: Vec<(String, Vec<u8>)>) -> TestServer {
        let map: Arc<HashMap<String, Vec<u8>>> = Arc::new(routes.into_iter().collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let map = map.clone();
                tokio::spawn(async move {
                    let mut req_buf = [0u8; 4096];
                    let n = match sock.read(&mut req_buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some(body) = map.get(path) {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(header.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    } else {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            )
                            .await;
                    }
                });
            }
        });
        TestServer { addr, handle }
    }

    struct Harness {
        _tmp: TempDir,
        game_dir: std::path::PathBuf,
        state_store: StateStore,
        engine: DeployEngine,
    }

    async fn setup_harness() -> Harness {
        let tmp = TempDir::new().expect("temp dir");
        let base_dir = tmp.path().join("cfg");
        let game_dir = tmp.path().join("game");
        fs::create_dir_all(&base_dir).expect("create base dir");
        fs::create_dir_all(&game_dir).expect("create game dir");
        fs::write(game_dir.join(GAME_EXE), b"exe").expect("write exe");

        let cfg_store = ConfigStore::new(base_dir);
        let mut cfg = Config::default();
        cfg.game_folders.insert(GAME_ID.into(), game_dir.clone());
        cfg_store.save(&cfg).await.expect("save cfg");

        let state_store = StateStore::new(cfg_store.state_path());
        let downloader = Downloader::with_http_allowed_for_tests(USER_AGENT).expect("downloader");
        let steam_det = SteamDetector::with_root(tmp.path().join("steam"));
        let (tx, _rx) = broadcast::channel::<CoreEvent>(64);
        let engine = DeployEngine::new(cfg_store, state_store.clone(), downloader, steam_det, tx);

        Harness {
            _tmp: tmp,
            game_dir,
            state_store,
            engine,
        }
    }

    fn sample_catalog(url: String, version: &str, archive_bytes: &[u8]) -> Catalog {
        Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            min_app_version: None,
            games: vec![Game {
                id: GAME_ID.into(),
                name: "Risk of Rain 2".into(),
                detect: GameDetect {
                    steam_app_id: Some(632360),
                    steam_folder_name: Some("Risk of Rain 2".into()),
                    executable: GAME_EXE.into(),
                },
            }],
            mods: vec![Mod {
                id: "alpha".into(),
                game_id: GAME_ID.into(),
                name: "Alpha".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: version.into(),
                role: Some("mod".into()),
                tags: vec![],
                min_app_version: None,
                requires: vec![],
                conflicts: vec![],
                recommends: vec![],
                download: ModDownload {
                    urls: vec![url],
                    filename: "alpha.zip".into(),
                    size_bytes: archive_bytes.len() as u64,
                    sha256: sha256_hex(archive_bytes),
                },
                install: ModInstall {
                    install_type: "archive".into(),
                    target_dir: "BepInEx".into(),
                    target_name: None,
                    archive_root: None,
                    strip_components: 0,
                    exclude: vec![],
                    preserve_paths: vec!["BepInEx/config/*.cfg".into()],
                },
                unsupported_strategy: false,
                requires_app_update: false,
            }],
        }
    }

    fn assert_tmp_empty(game_dir: &Path) {
        let tmp_dir = game_dir.join(".rainstaller").join("tmp");
        if tmp_dir.exists() {
            let entries: Vec<_> = fs::read_dir(&tmp_dir).expect("read tmp dir").collect();
            assert!(entries.is_empty(), "leftover tmp entries: {entries:?}");
        }
    }

    #[tokio::test]
    async fn reconcile_enabled_mod_and_skips_state_rewrite_when_unchanged() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("plugins/data.bin", b"asset-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");

        let state_path = h.state_store.path().to_path_buf();
        let mtime_before = fs::metadata(&state_path)
            .expect("stat state")
            .modified()
            .expect("mtime");

        tokio::time::sleep(Duration::from_millis(25)).await;
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile ok");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);
        assert_eq!(
            fs::metadata(&state_path)
                .expect("stat state")
                .modified()
                .expect("mtime"),
            mtime_before,
            "state.json must not be rewritten when status is unchanged"
        );

        // Modifying or deleting a preserved config must NEVER trigger drift.
        let cfg_path = h.game_dir.join("BepInEx/config/alpha.cfg");
        fs::write(&cfg_path, b"user-modified-config-longer").expect("modify cfg");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile modified cfg");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);
        fs::remove_file(&cfg_path).expect("remove cfg");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile deleted cfg");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);
        assert_eq!(
            fs::metadata(&state_path)
                .expect("stat state")
                .modified()
                .expect("mtime"),
            mtime_before
        );

        // Deleting a non-preserved file marks Drifted and persists state.
        let dll_path = h.game_dir.join("BepInEx/plugins/alpha.dll");
        fs::remove_file(&dll_path).expect("remove dll");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile drifted");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Drifted);
        let persisted = h.state_store.load().await.expect("load state");
        assert_eq!(
            persisted.games[GAME_ID].mods["alpha"].status,
            ModStatus::Drifted
        );

        // Wrong size still Drifted.
        fs::write(&dll_path, b"short").expect("write wrong size");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile wrong size");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Drifted);

        // Restoring exact size returns to Ok.
        fs::write(&dll_path, b"dll-bytes-v1").expect("restore dll");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile restored");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);
    }

    #[tokio::test]
    async fn reconcile_disabled_mod_checks_disabled_payload() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");
        // Modify preserved config before disabling so it stays on disk (preserved_on_disable = true).
        let cfg_path = h.game_dir.join("BepInEx/config/alpha.cfg");
        fs::write(&cfg_path, b"user-edited").expect("edit cfg");
        h.engine
            .disable_mod(GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("disable");

        // Preserved config stays in game dir; editing it while disabled must not fail reconcile.
        fs::write(&cfg_path, b"user-edited-again").expect("re-edit cfg");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile disabled ok");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);

        // Resizing payload in .rainstaller/disabled/alpha/ marks MissingPayload.
        let disabled_dll = disabled_mod_dir(&h.game_dir, "alpha").join("BepInEx/plugins/alpha.dll");
        fs::write(&disabled_dll, b"bad").expect("resize disabled dll");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile resized payload");
        assert_eq!(gs.mods["alpha"].status, ModStatus::MissingPayload);

        // Deleting payload in .rainstaller/disabled/alpha/ stays MissingPayload.
        fs::remove_file(&disabled_dll).expect("remove disabled dll");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile missing payload");
        assert_eq!(gs.mods["alpha"].status, ModStatus::MissingPayload);

        // Removing game_dir itself also marks MissingPayload.
        fs::remove_dir_all(&h.game_dir).expect("remove game dir");
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile absent game dir");
        assert_eq!(gs.mods["alpha"].status, ModStatus::MissingPayload);
    }

    #[tokio::test]
    async fn verify_mod_integrity_enabled_disabled_and_cancel() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("plugins/data.bin", b"asset-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");

        // Clean enabled mod.
        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify clean");
        assert!(vr.ok);
        assert!(vr.missing.is_empty());
        assert!(vr.corrupted.is_empty());
        assert!(!vr.missing_payload);
        assert!(vr.modified_configs.is_empty());

        // Modified preserved config keeps ok == true.
        fs::write(h.game_dir.join("BepInEx/config/alpha.cfg"), b"user-cfg").expect("edit cfg");
        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify modified cfg");
        assert!(vr.ok);
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/alpha.cfg"]);

        // Missing DLL + corrupted asset.
        fs::remove_file(h.game_dir.join("BepInEx/plugins/alpha.dll")).expect("remove dll");
        fs::write(
            h.game_dir.join("BepInEx/plugins/data.bin"),
            b"corrupt-bytes!!",
        )
        .expect("corrupt asset");
        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify broken");
        assert!(!vr.ok);
        assert_eq!(vr.missing, vec!["BepInEx/plugins/alpha.dll"]);
        assert_eq!(vr.corrupted, vec!["BepInEx/plugins/data.bin"]);
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/alpha.cfg"]);

        // Cancelled token returns AppError::Cancelled.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", cancelled)
            .await
            .expect_err("cancelled verify must fail");
        assert!(matches!(err, AppError::Cancelled));

        // Restore files, disable, and verify disabled payload checks.
        fs::write(
            h.game_dir.join("BepInEx/plugins/alpha.dll"),
            b"dll-bytes-v1",
        )
        .expect("restore dll");
        fs::write(
            h.game_dir.join("BepInEx/plugins/data.bin"),
            b"asset-bytes-v1",
        )
        .expect("restore asset");
        h.engine
            .disable_mod(GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("disable");

        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify disabled clean");
        assert!(vr.ok);
        assert!(!vr.missing_payload);
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/alpha.cfg"]);

        let disabled_dir = disabled_mod_dir(&h.game_dir, "alpha");
        fs::remove_file(disabled_dir.join("BepInEx/plugins/alpha.dll")).expect("del disabled dll");
        fs::write(disabled_dir.join("BepInEx/plugins/data.bin"), b"corrupt")
            .expect("corrupt disabled asset");
        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify disabled broken");
        assert!(!vr.ok);
        assert!(vr.missing_payload);
        assert_eq!(vr.missing, vec!["BepInEx/plugins/alpha.dll"]);
        assert_eq!(vr.corrupted, vec!["BepInEx/plugins/data.bin"]);
    }

    #[tokio::test]
    async fn repair_mod_enabled_restores_damaged_and_keeps_preserved_config() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("plugins/data.bin", b"asset-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");

        let dll_path = h.game_dir.join("BepInEx/plugins/alpha.dll");
        let asset_path = h.game_dir.join("BepInEx/plugins/data.bin");
        let cfg_path = h.game_dir.join("BepInEx/config/alpha.cfg");
        fs::remove_file(&dll_path).expect("delete dll");
        fs::write(&asset_path, b"corrupted").expect("corrupt asset");
        fs::write(&cfg_path, b"user-custom-config").expect("modify cfg");

        h.engine
            .repair_mod(Some(&cat), GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("repair enabled");

        assert_eq!(fs::read(&dll_path).expect("read dll"), b"dll-bytes-v1");
        assert_eq!(
            fs::read(&asset_path).expect("read asset"),
            b"asset-bytes-v1"
        );
        assert_eq!(
            fs::read(&cfg_path).expect("read cfg"),
            b"user-custom-config",
            "repair must never overwrite user-modified preserved config"
        );
        let st = h.state_store.load().await.expect("load state");
        assert_eq!(st.games[GAME_ID].mods["alpha"].status, ModStatus::Ok);
        assert_tmp_empty(&h.game_dir);
    }

    #[tokio::test]
    async fn repair_mod_disabled_restores_into_disabled_dir_only() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");
        // Modify preserved config before disabling so it stays on disk (preserved_on_disable = true).
        let cfg_path = h.game_dir.join("BepInEx/config/alpha.cfg");
        fs::write(&cfg_path, b"user-cfg").expect("edit cfg");
        h.engine
            .disable_mod(GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("disable");

        let disabled_dll = disabled_mod_dir(&h.game_dir, "alpha").join("BepInEx/plugins/alpha.dll");
        let game_dll = h.game_dir.join("BepInEx/plugins/alpha.dll");
        fs::remove_file(&disabled_dll).expect("delete disabled dll");

        h.engine
            .repair_mod(Some(&cat), GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("repair disabled");

        assert_eq!(
            fs::read(&disabled_dll).expect("read disabled dll"),
            b"dll-bytes-v1"
        );
        assert!(
            !game_dll.exists(),
            "repair of disabled mod must NOT write into game dir"
        );
        assert_eq!(fs::read(&cfg_path).expect("read cfg"), b"user-cfg");
        let st = h.state_store.load().await.expect("load state");
        assert_eq!(st.games[GAME_ID].mods["alpha"].status, ModStatus::Ok);
        assert_tmp_empty(&h.game_dir);
    }

    #[tokio::test]
    async fn repair_mod_rejects_missing_catalog_version_mismatch_and_cancel() {
        let h = setup_harness().await;
        let zip_v1 = make_zip(&[("plugins/alpha.dll", b"dll-v1")]);
        let zip_v2 = make_zip(&[("plugins/alpha.dll", b"dll-v2")]);
        let server = start_server(vec![
            ("/v1.zip".into(), zip_v1.clone()),
            ("/v2.zip".into(), zip_v2.clone()),
        ])
        .await;
        let cat_v1 = sample_catalog(format!("http://{}/v1.zip", server.addr), "1.0.0", &zip_v1);
        let cat_v2 = sample_catalog(format!("http://{}/v2.zip", server.addr), "2.0.0", &zip_v2);

        h.engine
            .install_mod(&cat_v1, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");
        fs::remove_file(h.game_dir.join("BepInEx/plugins/alpha.dll")).expect("delete dll");

        // No catalog provided.
        let err = h
            .engine
            .repair_mod(None, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect_err("repair without catalog must fail");
        assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");

        // Catalog serves different version.
        let err = h
            .engine
            .repair_mod(Some(&cat_v2), GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect_err("repair with mismatched version must fail");
        assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");

        // Cancelled token.
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = h
            .engine
            .repair_mod(Some(&cat_v1), GAME_ID, "alpha", cancelled)
            .await
            .expect_err("cancelled repair must fail");
        assert!(matches!(err, AppError::Cancelled));

        assert_tmp_empty(&h.game_dir);
    }

    #[tokio::test]
    async fn reconcile_game_deletes_empty_tmp_and_preserves_non_empty_tmp_and_siblings() {
        let h = setup_harness().await;
        let tmp_dir = h.game_dir.join(".rainstaller").join("tmp");
        let backups_dir = h.game_dir.join(".rainstaller").join("backups");
        let disabled_dir = h.game_dir.join(".rainstaller").join("disabled");
        fs::create_dir_all(&tmp_dir).expect("create tmp");
        fs::create_dir_all(&backups_dir).expect("create backups");
        fs::create_dir_all(&disabled_dir).expect("create disabled");

        // Pre-existing empty tmp removed even with no installed mods; siblings untouched.
        h.engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile empty mods");
        assert!(!tmp_dir.exists(), "empty tmp dir should be removed");
        assert!(backups_dir.exists(), "backups dir must remain");
        assert!(disabled_dir.exists(), "disabled dir must remain");

        // Install a mod, recreate empty tmp -> reconcile removes it.
        let zip = make_zip(&[("plugins/alpha.dll", b"dll-bytes")]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);
        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");

        fs::create_dir_all(&tmp_dir).expect("recreate empty tmp");
        h.engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile with empty tmp");
        assert!(!tmp_dir.exists(), "empty tmp dir should be removed");

        // Recreate non-empty tmp -> reconcile must preserve it and its contents.
        fs::create_dir_all(&tmp_dir).expect("recreate non-empty tmp");
        let keep = tmp_dir.join("keep.txt");
        fs::write(&keep, b"in-progress").expect("write keep");
        h.engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile with non-empty tmp");
        assert!(tmp_dir.exists(), "non-empty tmp dir must remain");
        assert_eq!(fs::read(&keep).expect("read keep"), b"in-progress");
    }

    #[tokio::test]
    async fn intact_preserved_config_on_disabled_mod_stays_ok_and_preserves_edits() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("config/alpha.cfg", b"default-config"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");
        let cfg_path = h.game_dir.join("BepInEx/config/alpha.cfg");
        fs::write(&cfg_path, b"user-edited").expect("edit cfg");
        h.engine
            .disable_mod(GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("disable");

        fs::write(&cfg_path, b"user-edited-while-disabled").expect("edit cfg while disabled");

        let gs = h.engine.reconcile_game(GAME_ID).await.expect("reconcile");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);

        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify");
        assert!(vr.ok);
        assert!(vr.missing.is_empty());
        assert!(!vr.missing_payload);
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/alpha.cfg"]);

        h.engine
            .enable_mod(None, GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("enable");
        assert_eq!(
            fs::read(&cfg_path).expect("read cfg"),
            b"user-edited-while-disabled"
        );
    }

    #[tokio::test]
    async fn deleted_while_disabled_preserved_config_detected_and_repaired_option_a() {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("plugins/alpha.dll", b"dll-bytes-v1"),
            ("config/deleted.cfg", b"stock-deleted"),
            ("config/intact.cfg", b"stock-intact"),
        ]);
        let server = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
        let cat = sample_catalog(format!("http://{}/alpha.zip", server.addr), "1.0.0", &zip);

        h.engine
            .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("install");
        let deleted_cfg = h.game_dir.join("BepInEx/config/deleted.cfg");
        let intact_cfg = h.game_dir.join("BepInEx/config/intact.cfg");
        fs::write(&deleted_cfg, b"user-deleted").expect("edit deleted.cfg");
        fs::write(&intact_cfg, b"user-intact").expect("edit intact.cfg");

        h.engine
            .disable_mod(GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("disable");

        // Delete one preserved config while disabled; leave sibling intact.
        fs::remove_file(&deleted_cfg).expect("delete preserved config");

        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile after delete");
        assert_eq!(gs.mods["alpha"].status, ModStatus::MissingPayload);

        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify after delete");
        assert!(!vr.ok);
        assert!(!vr.missing_payload);
        assert_eq!(vr.missing, vec!["BepInEx/config/deleted.cfg"]);
        assert!(vr.corrupted.is_empty());
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/intact.cfg"]);

        // Option A repair restores deleted.cfg into .rainstaller/disabled/alpha/ only.
        h.engine
            .repair_mod(Some(&cat), GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("repair disabled mod");

        let disabled_deleted =
            disabled_mod_dir(&h.game_dir, "alpha").join("BepInEx/config/deleted.cfg");
        let disabled_intact =
            disabled_mod_dir(&h.game_dir, "alpha").join("BepInEx/config/intact.cfg");
        assert_eq!(
            fs::read(&disabled_deleted).expect("read restored disabled cfg"),
            b"stock-deleted"
        );
        assert!(
            !deleted_cfg.exists(),
            "repair of disabled mod must not write restored config into game dir"
        );
        assert!(!disabled_intact.exists());
        assert_eq!(fs::read(&intact_cfg).expect("read intact"), b"user-intact");

        let st = h.state_store.load().await.expect("load state");
        let alpha = &st.games[GAME_ID].mods["alpha"];
        assert_eq!(alpha.status, ModStatus::Ok);
        let f_del = alpha
            .files
            .iter()
            .find(|f| f.rel_path == "BepInEx/config/deleted.cfg")
            .expect("deleted.cfg file record");
        let f_intact = alpha
            .files
            .iter()
            .find(|f| f.rel_path == "BepInEx/config/intact.cfg")
            .expect("intact.cfg file record");
        assert!(!f_del.preserved_on_disable);
        assert!(f_intact.preserved_on_disable);
        assert_tmp_empty(&h.game_dir);

        // Post-repair reconcile & verify are clean, and enable deploys stock deleted.cfg + keeps intact.cfg.
        let gs = h
            .engine
            .reconcile_game(GAME_ID)
            .await
            .expect("reconcile post-repair");
        assert_eq!(gs.mods["alpha"].status, ModStatus::Ok);
        let vr = h
            .engine
            .verify_mod_integrity(GAME_ID, "alpha", CancellationToken::new())
            .await
            .expect("verify post-repair");
        assert!(vr.ok);
        assert!(vr.missing.is_empty());
        assert_eq!(vr.modified_configs, vec!["BepInEx/config/intact.cfg"]);

        h.engine
            .enable_mod(None, GAME_ID, "alpha", false, CancellationToken::new())
            .await
            .expect("enable post-repair");
        assert_eq!(
            fs::read(&deleted_cfg).expect("read enabled deleted.cfg"),
            b"stock-deleted"
        );
        assert_eq!(
            fs::read(&intact_cfg).expect("read enabled intact.cfg"),
            b"user-intact"
        );
    }
}
