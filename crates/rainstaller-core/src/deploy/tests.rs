use super::fs_ops::*;
use super::*;
use crate::{
    catalog::{Catalog, Game, GameDetect, Mod, ModDownload},
    config::{Config, USER_AGENT},
    state::{InstalledMod, ModStatus, backup_filename, normalize_path_key},
};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, io::Write, net::SocketAddr, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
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

async fn start_slow_server(route: String, total_bytes: usize, delay: Duration) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let route = route.clone();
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
                if path != route {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    return;
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {total_bytes}\r\nConnection: close\r\n\r\n"
                );
                if sock.write_all(header.as_bytes()).await.is_err() {
                    return;
                }
                let chunk = vec![b'x'; 1024];
                let mut sent = 0;
                while sent < total_bytes {
                    let to_send = chunk.len().min(total_bytes - sent);
                    if sock.write_all(&chunk[..to_send]).await.is_err() {
                        return;
                    }
                    sent += to_send;
                    tokio::time::sleep(delay).await;
                }
            });
        }
    });
    TestServer { addr, handle }
}

struct Harness {
    _meta_dir: TempDir,
    _game_dir: TempDir,
    game_path: PathBuf,
    cfg_store: ConfigStore,
    state_store: StateStore,
    engine: DeployEngine,
}

async fn setup_harness() -> Harness {
    let meta_dir = TempDir::new().expect("meta dir");
    let game_dir = TempDir::new().expect("game dir");
    let game_path = game_dir.path().to_path_buf();
    fs::write(game_path.join(GAME_EXE), b"exe").expect("write exe");

    let cfg_store = ConfigStore::new(meta_dir.path().to_path_buf());
    let mut cfg = Config::default();
    cfg.game_folders.insert(GAME_ID.into(), game_path.clone());
    cfg_store.save(&cfg).await.expect("save cfg");

    let state_store = StateStore::new(cfg_store.state_path());
    let downloader = Downloader::with_http_allowed_for_tests(USER_AGENT).expect("test downloader");
    let steam_det = SteamDetector::with_root(meta_dir.path().join("no-steam"));
    let (tx, _rx) = broadcast::channel(64);
    let engine = DeployEngine::new(
        cfg_store.clone(),
        state_store.clone(),
        downloader,
        steam_det,
        tx,
    );
    Harness {
        _meta_dir: meta_dir,
        _game_dir: game_dir,
        game_path,
        cfg_store,
        state_store,
        engine,
    }
}

fn base_game() -> Game {
    Game {
        id: GAME_ID.into(),
        name: "Risk of Rain 2".into(),
        detect: GameDetect {
            steam_app_id: Some(632360),
            steam_folder_name: Some("Risk of Rain 2".into()),
            executable: GAME_EXE.into(),
        },
    }
}

fn make_archive_mod(
    id: &str,
    version: &str,
    role: Option<&str>,
    requires: Vec<&str>,
    url: String,
    bytes: &[u8],
    preserve_paths: Vec<&str>,
) -> Mod {
    Mod {
        id: id.into(),
        game_id: GAME_ID.into(),
        name: format!("Mod {id}"),
        summary: String::new(),
        description: None,
        author: None,
        version: version.into(),
        role: role.map(str::to_string),
        tags: vec![],
        min_app_version: None,
        requires: requires.into_iter().map(str::to_string).collect(),
        conflicts: vec![],
        recommends: vec![],
        download: ModDownload {
            urls: vec![url],
            filename: format!("{id}-{version}.zip"),
            size_bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        },
        install: ModInstall {
            install_type: "archive".into(),
            target_dir: String::new(),
            target_name: None,
            archive_root: None,
            strip_components: 0,
            exclude: vec![],
            preserve_paths: preserve_paths.into_iter().map(str::to_string).collect(),
        },
        unsupported_strategy: false,
        requires_app_update: false,
    }
}

fn assert_tmp_clean(game_dir: &Path) {
    let tmp_dir = rainstaller_dir(game_dir).join("tmp");
    if tmp_dir.exists() {
        let entries: Vec<_> = fs::read_dir(&tmp_dir)
            .expect("read tmp dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert!(entries.is_empty(), "leftover tmp entries: {entries:?}");
    }
}

#[tokio::test]
async fn install_mod_with_dependency_and_unmanaged_bepinex_notice() {
    let h = setup_harness().await;
    fs::create_dir_all(h.game_path.join("BepInEx").join("plugins")).expect("mkdir");

    let fw_zip = make_zip(&[
        ("winhttp.dll", b"doorstop"),
        ("BepInEx/core/core.dll", b"core"),
    ]);
    let plugin_zip = make_zip(&[
        ("BepInEx/plugins/my.dll", b"plugin-v1"),
        ("BepInEx/config/my.cfg", b"default-cfg"),
    ]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/plugin.zip".into(), plugin_zip.clone()),
    ])
    .await;

    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "bepinex",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "plugin",
                "1.0.0",
                Some("plugin"),
                vec!["bepinex"],
                format!("http://{}/plugin.zip", srv.addr),
                &plugin_zip,
                vec![],
            ),
        ],
    };

    let res = h
        .engine
        .install_mod(&cat, GAME_ID, "plugin", CancellationToken::new())
        .await
        .expect("install plugin");
    assert_eq!(res.installed, vec!["bepinex", "plugin"]);
    assert_eq!(res.notices.len(), 1);
    assert!(res.notices[0].contains("BepInEx"));

    assert_eq!(
        fs::read(h.game_path.join("winhttp.dll")).unwrap(),
        b"doorstop"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/my.dll")).unwrap(),
        b"plugin-v1"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/my.cfg")).unwrap(),
        b"default-cfg"
    );

    let st = h.state_store.load().await.expect("load state");
    assert_eq!(st.schema_version, 2);
    let gs = &st.games[GAME_ID];
    assert_eq!(gs.deployed_root.as_deref(), Some(h.game_path.as_path()));
    assert!(gs.mods["bepinex"].enabled);
    assert!(gs.mods["plugin"].enabled);
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn install_mod_rejects_collision_and_cleans_stage() {
    let h = setup_harness().await;
    let zip_a = make_zip(&[("BepInEx/plugins/shared.dll", b"aaa")]);
    let zip_b = make_zip(&[("bepinex/plugins/SHARED.dll", b"bbb")]);
    let srv = start_server(vec![
        ("/a.zip".into(), zip_a.clone()),
        ("/b.zip".into(), zip_b.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &zip_a,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/b.zip", srv.addr),
                &zip_b,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    let err = h
        .engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect_err("collision must fail");
    assert!(matches!(err, AppError::Conflict { .. }), "got {err:?}");
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/shared.dll")).unwrap(),
        b"aaa"
    );
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn install_backs_up_unowned_file_and_disable_restores_and_deletes_bak() {
    let h = setup_harness().await;
    let target = h.game_path.join("winhttp.dll");
    fs::write(&target, b"original-winhttp").expect("write original");

    let fw_zip = make_zip(&[("winhttp.dll", b"modded-winhttp")]);
    let srv = start_server(vec![("/fw.zip".into(), fw_zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "fw",
            "1.0.0",
            Some("framework"),
            vec![],
            format!("http://{}/fw.zip", srv.addr),
            &fw_zip,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "fw", CancellationToken::new())
        .await
        .expect("install fw");
    assert_eq!(fs::read(&target).unwrap(), b"modded-winhttp");
    let bak_path = backups_dir(&h.game_path).join(backup_filename("winhttp.dll"));
    assert_eq!(fs::read(&bak_path).unwrap(), b"original-winhttp");

    h.engine
        .disable_mod(GAME_ID, "fw", false, CancellationToken::new())
        .await
        .expect("disable fw");
    assert_eq!(fs::read(&target).unwrap(), b"original-winhttp");
    assert!(
        !bak_path.exists(),
        "backup blob must be deleted after commit"
    );
    assert_eq!(
        fs::read(disabled_mod_dir(&h.game_path, "fw").join("winhttp.dll")).unwrap(),
        b"modded-winhttp"
    );
    let st = h.state_store.load().await.expect("state");
    assert!(
        !st.games[GAME_ID]
            .backups
            .contains_key(&normalize_path_key("winhttp.dll"))
    );
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn disable_and_enable_zero_copy_preserve_config_and_enforce_deps() {
    let h = setup_harness().await;
    let fw_zip = make_zip(&[("BepInEx/core/fw.dll", b"fw")]);
    let plugin_zip = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p"),
        ("BepInEx/config/p.cfg", b"default"),
    ]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/p.zip".into(), plugin_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "p",
                "1.0.0",
                Some("plugin"),
                vec!["fw"],
                format!("http://{}/p.zip", srv.addr),
                &plugin_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
        .await
        .expect("install p");

    fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"user-edited").expect("edit cfg");

    let err = h
        .engine
        .disable_mod(GAME_ID, "fw", false, CancellationToken::new())
        .await
        .expect_err("must reject disabling required dep");
    assert!(matches!(err, AppError::Dependents { .. }), "got {err:?}");

    let disabled = h
        .engine
        .disable_mod(GAME_ID, "fw", true, CancellationToken::new())
        .await
        .expect("cascade disable");
    assert_eq!(disabled, vec!["p", "fw"]);
    assert!(!h.game_path.join("BepInEx/plugins/p.dll").exists());
    assert!(!h.game_path.join("BepInEx/core/fw.dll").exists());
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"user-edited"
    );
    assert_eq!(
        fs::read(disabled_mod_dir(&h.game_path, "p").join("BepInEx/plugins/p.dll")).unwrap(),
        b"p"
    );

    let err = h
        .engine
        .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
        .await
        .expect_err("must reject disabled dep");
    assert!(matches!(err, AppError::MissingDeps { .. }), "got {err:?}");

    let enabled = h
        .engine
        .enable_mod(None, GAME_ID, "p", true, CancellationToken::new())
        .await
        .expect("enable with deps");
    assert_eq!(enabled, vec!["fw", "p"]);
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/p.dll")).unwrap(),
        b"p"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"user-edited"
    );
    assert!(!disabled_mod_dir(&h.game_path, "p").exists());
    assert!(!disabled_mod_dir(&h.game_path, "fw").exists());
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn update_mod_enabled_disabled_and_update_all_topo_order() {
    let h = setup_harness().await;
    fs::write(h.game_path.join("old-only.txt"), b"orig-old").expect("orig old");

    let dep_v1 = make_zip(&[("BepInEx/core/dep.dll", b"dep-v1")]);
    let dep_v2 = make_zip(&[("BepInEx/core/dep.dll", b"dep-v2")]);
    let app_v1 = make_zip(&[
        ("BepInEx/plugins/app.dll", b"app-v1"),
        ("BepInEx/config/app.cfg", b"cfg-v1"),
        ("old-only.txt", b"mod-old-v1"),
    ]);
    let app_v2 = make_zip(&[
        ("BepInEx/plugins/app.dll", b"app-v2"),
        ("BepInEx/config/app.cfg", b"cfg-v2"),
    ]);
    let off_v1 = make_zip(&[("BepInEx/plugins/off.dll", b"off-v1")]);
    let off_v2 = make_zip(&[("BepInEx/plugins/off.dll", b"off-v2")]);

    let srv = start_server(vec![
        ("/dep1.zip".into(), dep_v1.clone()),
        ("/dep2.zip".into(), dep_v2.clone()),
        ("/app1.zip".into(), app_v1.clone()),
        ("/app2.zip".into(), app_v2.clone()),
        ("/off1.zip".into(), off_v1.clone()),
        ("/off2.zip".into(), off_v2.clone()),
    ])
    .await;

    let cat_v1 = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "dep",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/dep1.zip", srv.addr),
                &dep_v1,
                vec![],
            ),
            make_archive_mod(
                "app",
                "1.0.0",
                Some("plugin"),
                vec!["dep"],
                format!("http://{}/app1.zip", srv.addr),
                &app_v1,
                vec![],
            ),
            make_archive_mod(
                "off",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/off1.zip", srv.addr),
                &off_v1,
                vec![],
            ),
        ],
    };
    h.engine
        .install_mod(&cat_v1, GAME_ID, "app", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "off", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .disable_mod(GAME_ID, "off", false, CancellationToken::new())
        .await
        .unwrap();

    fs::write(h.game_path.join("BepInEx/config/app.cfg"), b"cfg-user").unwrap();

    let cat_v2 = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "dep",
                "beta-2",
                Some("framework"),
                vec![],
                format!("http://{}/dep2.zip", srv.addr),
                &dep_v2,
                vec![],
            ),
            make_archive_mod(
                "app",
                "2.0.0",
                Some("plugin"),
                vec!["dep"],
                format!("http://{}/app2.zip", srv.addr),
                &app_v2,
                vec![],
            ),
            make_archive_mod(
                "off",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/off2.zip", srv.addr),
                &off_v2,
                vec![],
            ),
        ],
    };

    let mut cat_bad = cat_v2.clone();
    cat_bad.mods[1].download.urls = vec![format!("http://{}/missing.zip", srv.addr)];
    assert!(
        h.engine
            .update_mod(&cat_bad, GAME_ID, "app", CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/app.dll")).unwrap(),
        b"app-v1"
    );
    assert_eq!(
        fs::read(h.game_path.join("old-only.txt")).unwrap(),
        b"mod-old-v1"
    );

    let res = h
        .engine
        .update_all(&cat_v2, GAME_ID, CancellationToken::new())
        .await
        .expect("update_all");
    assert_eq!(res.updated, vec!["dep", "app", "off"]);
    assert!(res.failed.is_empty());

    assert_eq!(
        fs::read(h.game_path.join("BepInEx/core/dep.dll")).unwrap(),
        b"dep-v2"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/app.dll")).unwrap(),
        b"app-v2"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/app.cfg")).unwrap(),
        b"cfg-user"
    );
    assert_eq!(
        fs::read(h.game_path.join("old-only.txt")).unwrap(),
        b"orig-old"
    );
    assert!(
        !backups_dir(&h.game_path)
            .join(backup_filename("old-only.txt"))
            .exists()
    );
    assert_eq!(
        fs::read(disabled_mod_dir(&h.game_path, "off").join("BepInEx/plugins/off.dll")).unwrap(),
        b"off-v2"
    );
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn uninstall_mod_enabled_disabled_cascade_and_remove_modified_configs() {
    let h = setup_harness().await;
    let fw_zip = make_zip(&[("BepInEx/core/fw.dll", b"fw")]);
    let p_zip = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p"),
        ("BepInEx/config/p.cfg", b"default"),
    ]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/p.zip".into(), p_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "p",
                "1.0.0",
                Some("plugin"),
                vec!["fw"],
                format!("http://{}/p.zip", srv.addr),
                &p_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited").unwrap();

    let err = h
        .engine
        .uninstall_mod(GAME_ID, "fw", false, false, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Dependents { .. }), "got {err:?}");

    h.engine
        .disable_mod(GAME_ID, "p", false, CancellationToken::new())
        .await
        .unwrap();
    let removed = h
        .engine
        .uninstall_mod(GAME_ID, "p", false, false, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(removed, vec!["p"]);
    assert!(!disabled_mod_dir(&h.game_path, "p").exists());
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"edited"
    );

    // Reinstall p (backing up the pre-existing "edited" cfg), edit again,
    // then cascade uninstall fw with remove_modified_configs = true -> restores backed-up "edited".
    h.engine
        .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited-again").unwrap();
    let removed2 = h
        .engine
        .uninstall_mod(GAME_ID, "fw", true, true, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(removed2, vec!["p", "fw"]);
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"edited"
    );
    assert!(
        !rainstaller_dir(&h.game_path).exists(),
        "empty .rainstaller dir should be pruned"
    );

    // Fresh install without pre-existing cfg + edit + remove_modified_configs = true -> deletes cfg completely.
    fs::remove_file(h.game_path.join("BepInEx/config/p.cfg")).unwrap();
    h.engine
        .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"edited-fresh").unwrap();
    let removed3 = h
        .engine
        .uninstall_mod(GAME_ID, "fw", true, true, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(removed3, vec!["p", "fw"]);
    assert!(!h.game_path.join("BepInEx/config/p.cfg").exists());
    assert!(
        !rainstaller_dir(&h.game_path).exists(),
        "empty .rainstaller dir should be pruned"
    );
}

#[tokio::test]
async fn cancel_operation_cleans_stage_dir() {
    let h = setup_harness().await;
    let srv = start_slow_server("/slow.zip".into(), 512 * 1024, Duration::from_millis(20)).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![Mod {
            id: "slow".into(),
            game_id: GAME_ID.into(),
            name: "Slow".into(),
            summary: String::new(),
            description: None,
            author: None,
            version: "1.0.0".into(),
            role: Some("plugin".into()),
            tags: vec![],
            min_app_version: None,
            requires: vec![],
            conflicts: vec![],
            recommends: vec![],
            download: ModDownload {
                urls: vec![format!("http://{}/slow.zip", srv.addr)],
                filename: "slow.zip".into(),
                size_bytes: 512 * 1024,
                sha256: "0".repeat(64),
            },
            install: ModInstall {
                install_type: "archive".into(),
                target_dir: String::new(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: vec![],
                preserve_paths: vec![],
            },
            unsupported_strategy: false,
            requires_app_update: false,
        }],
    };

    let engine = h.engine.clone();
    let cancel_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        engine.cancel_operation("slow")
    });
    let err = h
        .engine
        .install_mod(&cat, GAME_ID, "slow", CancellationToken::new())
        .await
        .expect_err("cancelled install must fail");
    let _ = cancel_task.await;
    assert!(matches!(err, AppError::Cancelled), "got {err:?}");
    assert_tmp_clean(&h.game_path);
    let st = h.state_store.load().await.unwrap();
    assert!(st.games.get(GAME_ID).is_none_or(|g| g.mods.is_empty()));
}

#[tokio::test]
async fn set_and_reset_game_folder_respect_enabled_mods() {
    let h = setup_harness().await;
    let other_dir = TempDir::new().expect("other dir");
    fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

    let zip = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &zip,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();

    let err = h
        .engine
        .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::EnabledModsExist { .. }),
        "got {err:?}"
    );

    let err = h.engine.reset_game_folder(GAME_ID).await.unwrap_err();
    assert!(
        matches!(err, AppError::EnabledModsExist { .. }),
        "got {err:?}"
    );

    h.engine
        .disable_mod(GAME_ID, "a", false, CancellationToken::new())
        .await
        .unwrap();

    h.engine
        .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
        .await
        .unwrap();
    let cfg = h.cfg_store.load().await.unwrap();
    assert_eq!(
        cfg.game_folders.get(GAME_ID),
        Some(&other_dir.path().to_path_buf())
    );

    h.engine.reset_game_folder(GAME_ID).await.unwrap();
    let cfg = h.cfg_store.load().await.unwrap();
    assert!(!cfg.game_folders.contains_key(GAME_ID));
}

#[cfg(windows)]
mod windows_lock_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    fn lock_exclusive(path: &Path) -> fs::File {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)
            .expect("open exclusive lock")
    }

    #[tokio::test]
    async fn install_mod_rolls_back_on_locked_second_file() {
        let h = setup_harness().await;
        let f1 = h.game_path.join("a.dll");
        let f2 = h.game_path.join("b.dll");
        fs::write(&f1, b"orig-a").unwrap();
        fs::write(&f2, b"orig-b").unwrap();

        let zip = make_zip(&[("a.dll", b"new-a"), ("b.dll", b"new-b")]);
        let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m.zip", srv.addr),
                &zip,
                vec![],
            )],
        };

        let _guard = lock_exclusive(&f2);
        let err = h
            .engine
            .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
            .await
            .expect_err("locked file must fail");
        assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
        drop(_guard);

        assert_eq!(fs::read(&f1).unwrap(), b"orig-a");
        assert_eq!(fs::read(&f2).unwrap(), b"orig-b");
        assert!(
            !backups_dir(&h.game_path)
                .join(backup_filename("a.dll"))
                .exists()
        );
        let st = h.state_store.load().await.unwrap();
        assert!(st.games.get(GAME_ID).is_none_or(|g| g.mods.is_empty()));
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn disable_mod_rolls_back_on_locked_second_file() {
        let h = setup_harness().await;
        let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
        let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m.zip", srv.addr),
                &zip,
                vec![],
            )],
        };
        h.engine
            .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
            .await
            .unwrap();

        let _guard = lock_exclusive(&h.game_path.join("b.dll"));
        let err = h
            .engine
            .disable_mod(GAME_ID, "m", false, CancellationToken::new())
            .await
            .expect_err("locked file must fail");
        assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
        drop(_guard);

        assert_eq!(fs::read(h.game_path.join("a.dll")).unwrap(), b"mod-a");
        assert_eq!(fs::read(h.game_path.join("b.dll")).unwrap(), b"mod-b");
        assert!(!disabled_mod_dir(&h.game_path, "m").join("a.dll").exists());
        let st = h.state_store.load().await.unwrap();
        assert!(st.games[GAME_ID].mods["m"].enabled);
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn enable_mod_rolls_back_on_locked_second_file() {
        let h = setup_harness().await;
        let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
        let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m.zip", srv.addr),
                &zip,
                vec![],
            )],
        };
        h.engine
            .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
            .await
            .unwrap();
        h.engine
            .disable_mod(GAME_ID, "m", false, CancellationToken::new())
            .await
            .unwrap();

        let f2 = h.game_path.join("b.dll");
        fs::write(&f2, b"blocker").unwrap();
        let _guard = lock_exclusive(&f2);

        let err = h
            .engine
            .enable_mod(None, GAME_ID, "m", false, CancellationToken::new())
            .await
            .expect_err("locked file must fail");
        assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
        drop(_guard);

        assert!(!h.game_path.join("a.dll").exists());
        assert_eq!(fs::read(&f2).unwrap(), b"blocker");
        assert_eq!(
            fs::read(disabled_mod_dir(&h.game_path, "m").join("a.dll")).unwrap(),
            b"mod-a"
        );
        assert_eq!(
            fs::read(disabled_mod_dir(&h.game_path, "m").join("b.dll")).unwrap(),
            b"mod-b"
        );
        let st = h.state_store.load().await.unwrap();
        assert!(!st.games[GAME_ID].mods["m"].enabled);
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn update_mod_rolls_back_on_locked_second_file() {
        let h = setup_harness().await;
        let v1 = make_zip(&[
            ("a.dll", b"a-v1"),
            ("b.dll", b"b-v1"),
            ("old.txt", b"old-v1"),
        ]);
        let v2 = make_zip(&[("a.dll", b"a-v2"), ("b.dll", b"b-v2")]);
        let srv = start_server(vec![
            ("/v1.zip".into(), v1.clone()),
            ("/v2.zip".into(), v2.clone()),
        ])
        .await;
        let cat_v1 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/v1.zip", srv.addr),
                &v1,
                vec![],
            )],
        };
        let cat_v2 = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "2.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/v2.zip", srv.addr),
                &v2,
                vec![],
            )],
        };
        h.engine
            .install_mod(&cat_v1, GAME_ID, "m", CancellationToken::new())
            .await
            .unwrap();

        let _guard = lock_exclusive(&h.game_path.join("b.dll"));
        let err = h
            .engine
            .update_mod(&cat_v2, GAME_ID, "m", CancellationToken::new())
            .await
            .expect_err("locked file must fail");
        assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
        drop(_guard);

        assert_eq!(fs::read(h.game_path.join("a.dll")).unwrap(), b"a-v1");
        assert_eq!(fs::read(h.game_path.join("b.dll")).unwrap(), b"b-v1");
        assert_eq!(fs::read(h.game_path.join("old.txt")).unwrap(), b"old-v1");
        let st = h.state_store.load().await.unwrap();
        assert_eq!(st.games[GAME_ID].mods["m"].version, "1.0.0");
        assert_tmp_clean(&h.game_path);
    }

    #[tokio::test]
    async fn remove_files_rolls_back_restored_bak_over_deleted_file_on_locked_second_file() {
        let h = setup_harness().await;
        let f1 = h.game_path.join("a.dll");
        let f2 = h.game_path.join("b.dll");
        fs::write(&f1, b"orig-a").unwrap();
        fs::write(&f2, b"orig-b").unwrap();

        let zip = make_zip(&[("a.dll", b"mod-a"), ("b.dll", b"mod-b")]);
        let srv = start_server(vec![("/m.zip".into(), zip.clone())]).await;
        let cat = Catalog {
            schema_version: 2,
            catalog_id: "test".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![base_game()],
            mods: vec![make_archive_mod(
                "m",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/m.zip", srv.addr),
                &zip,
                vec![],
            )],
        };
        h.engine
            .install_mod(&cat, GAME_ID, "m", CancellationToken::new())
            .await
            .unwrap();

        // Simulate user deleting a.dll externally while b.dll is locked.
        fs::remove_file(&f1).unwrap();
        let _guard = lock_exclusive(&f2);
        let err = h
            .engine
            .uninstall_mod(GAME_ID, "m", false, false, CancellationToken::new())
            .await
            .expect_err("locked file must fail");
        assert!(matches!(err, AppError::FileLocked { .. }), "got {err:?}");
        drop(_guard);

        // Restored backup over the externally deleted file must have been rolled back.
        assert!(
            !f1.exists(),
            "restored .bak over deleted file must be undone"
        );
        assert_eq!(fs::read(&f2).unwrap(), b"mod-b");
        assert_eq!(
            fs::read(backups_dir(&h.game_path).join(backup_filename("a.dll"))).unwrap(),
            b"orig-a"
        );
        let st = h.state_store.load().await.unwrap();
        assert!(st.games[GAME_ID].mods.contains_key("m"));
        assert_tmp_clean(&h.game_path);
    }
}

#[tokio::test]
async fn enabled_mods_never_persist_preserved_on_disable() {
    let h = setup_harness().await;
    let v1 = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p-v1"),
        ("BepInEx/config/p.cfg", b"cfg-v1"),
    ]);
    let v2 = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p-v2"),
        ("BepInEx/config/p.cfg", b"cfg-v2"),
    ]);
    let srv = start_server(vec![
        ("/v1.zip".into(), v1.clone()),
        ("/v2.zip".into(), v2.clone()),
    ])
    .await;
    let cat_v1 = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "p",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/v1.zip", srv.addr),
            &v1,
            vec![],
        )],
    };
    let cat_v2 = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "p",
            "2.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/v2.zip", srv.addr),
            &v2,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat_v1, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    fs::write(h.game_path.join("BepInEx/config/p.cfg"), b"user-cfg").unwrap();

    h.engine
        .disable_mod(GAME_ID, "p", false, CancellationToken::new())
        .await
        .unwrap();
    let st_off = h.state_store.load().await.unwrap();
    let cfg_off = st_off.games[GAME_ID].mods["p"]
        .files
        .iter()
        .find(|f| f.rel_path.ends_with("p.cfg"))
        .unwrap();
    assert!(cfg_off.preserved_on_disable);

    h.engine
        .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
        .await
        .unwrap();
    let st_on = h.state_store.load().await.unwrap();
    assert!(
        st_on.games[GAME_ID].mods["p"]
            .files
            .iter()
            .all(|f| !f.preserved_on_disable)
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"user-cfg"
    );

    h.engine
        .update_mod(&cat_v2, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    let st_upd = h.state_store.load().await.unwrap();
    assert!(
        st_upd.games[GAME_ID].mods["p"]
            .files
            .iter()
            .all(|f| !f.preserved_on_disable)
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/config/p.cfg")).unwrap(),
        b"user-cfg"
    );
}

#[tokio::test]
async fn set_game_folder_rejects_switch_when_enabled_mods_with_unset_deployed_root() {
    let h = setup_harness().await;
    let other_dir = TempDir::new().expect("other dir");
    fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

    h.state_store
        .update(|s| {
            let gs = s.ensure_game(GAME_ID);
            gs.deployed_root = None;
            gs.mods.insert(
                "m".into(),
                InstalledMod {
                    id: "m".into(),
                    game_id: GAME_ID.into(),
                    name: "M".into(),
                    version: "1.0.0".into(),
                    role: "plugin".into(),
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: vec![],
                    conflicts: vec![],
                    installed_at: String::new(),
                    updated_at: String::new(),
                    files: vec![],
                },
            );
            Ok(())
        })
        .await
        .unwrap();

    let err = h
        .engine
        .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
        .await
        .expect_err("must reject switching when enabled mod exists with None deployed_root");
    assert!(
        matches!(err, AppError::EnabledModsExist { .. }),
        "got {err:?}"
    );
}

#[tokio::test]
async fn install_and_update_all_reject_unsafe_mod_ids() {
    let h = setup_harness().await;
    let bad_zip = make_zip(&[("BepInEx/plugins/bad.dll", b"bad")]);
    let srv = start_server(vec![("/bad.zip".into(), bad_zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "../evil",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/bad.zip", srv.addr),
                &bad_zip,
                vec![],
            ),
            make_archive_mod(
                "good",
                "1.0.0",
                Some("plugin"),
                vec!["../evil"],
                format!("http://{}/bad.zip", srv.addr),
                &bad_zip,
                vec![],
            ),
        ],
    };

    let err = h
        .engine
        .install_mod(&cat, GAME_ID, "good", CancellationToken::new())
        .await
        .expect_err("unsafe dep mod_id must fail");
    assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");

    let gd = h.game_path.clone();
    h.state_store
        .update(move |s| {
            let gs = s.ensure_game(GAME_ID);
            gs.deployed_root = Some(gd);
            gs.mods.insert(
                "../evil".into(),
                InstalledMod {
                    id: "../evil".into(),
                    game_id: GAME_ID.into(),
                    name: "Evil".into(),
                    version: "0.1.0".into(),
                    role: "plugin".into(),
                    enabled: true,
                    status: ModStatus::Ok,
                    requires: vec![],
                    conflicts: vec![],
                    installed_at: String::new(),
                    updated_at: String::new(),
                    files: vec![],
                },
            );
            Ok(())
        })
        .await
        .unwrap();

    let err = h
        .engine
        .update_all(&cat, GAME_ID, CancellationToken::new())
        .await
        .expect_err("update_all must reject unsafe mod_id");
    assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
}

#[tokio::test]
async fn install_enable_and_update_enforce_conflicts_and_min_app_version() {
    let h = setup_harness().await;
    let z_a = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
    let z_b = make_zip(&[("BepInEx/plugins/b.dll", b"b")]);
    let srv = start_server(vec![
        ("/a.zip".into(), z_a.clone()),
        ("/b.zip".into(), z_b.clone()),
    ])
    .await;

    let mut mod_a = make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a.zip", srv.addr),
        &z_a,
        vec![],
    );
    mod_a.conflicts = vec!["b".into()];
    let mut mod_b = make_archive_mod(
        "b",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/b.zip", srv.addr),
        &z_b,
        vec![],
    );
    let mut cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![mod_a.clone(), mod_b.clone()],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    let err = h
        .engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect_err("install b conflicts with a");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

    h.engine
        .disable_mod(GAME_ID, "a", false, CancellationToken::new())
        .await
        .expect("disable a");
    h.engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect("install b while a disabled");

    let err = h
        .engine
        .enable_mod(Some(&cat), GAME_ID, "a", false, CancellationToken::new())
        .await
        .expect_err("enable a conflicts with enabled b");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

    // requires_app_update blocks update_mod
    mod_b.version = "2.0.0".into();
    mod_b.requires_app_update = true;
    mod_b.min_app_version = Some("99.0.0".into());
    cat.mods[1] = mod_b;
    let err = h
        .engine
        .update_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect_err("requires_app_update must block update");
    assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
}

#[tokio::test]
async fn set_and_reset_game_folder_recover_when_old_folder_deleted() {
    let h = setup_harness().await;
    let new_dir = TempDir::new().expect("new dir");
    fs::write(new_dir.path().join(GAME_EXE), b"exe").expect("write exe");
    fs::write(h.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");

    let z_a = make_zip(&[("winhttp.dll", b"modded"), ("BepInEx/plugins/a.dll", b"a")]);
    let z_b = make_zip(&[("BepInEx/plugins/b.dll", b"b")]);
    let z_c = make_zip(&[("BepInEx/plugins/c.dll", b"c")]);
    let srv = start_server(vec![
        ("/a.zip".into(), z_a.clone()),
        ("/b.zip".into(), z_b.clone()),
        ("/c.zip".into(), z_c.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &z_a,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/b.zip", srv.addr),
                &z_b,
                vec![],
            ),
            make_archive_mod(
                "c",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/c.zip", srv.addr),
                &z_c,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .disable_mod(GAME_ID, "b", false, CancellationToken::new())
        .await
        .unwrap();
    assert!(
        !h.state_store.load().await.unwrap().games[GAME_ID]
            .backups
            .is_empty()
    );

    fs::remove_dir_all(&h.game_path).expect("delete old game dir");

    // Reconcile must not wipe state when the folder is missing (e.g. unplugged drive).
    let rec = h.engine.reconcile_game(GAME_ID).await.unwrap();
    assert_eq!(rec.mods.len(), 2);
    assert!(rec.mods["a"].enabled);
    assert!(!rec.backups.is_empty());

    // install_mod and enable_mod must still fail when the folder is missing.
    let install_err = h
        .engine
        .install_mod(&cat, GAME_ID, "c", CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(install_err, AppError::GameExeMissing { .. }));
    let enable_err = h
        .engine
        .enable_mod(Some(&cat), GAME_ID, "b", false, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(matches!(enable_err, AppError::GameExeMissing { .. }));

    let cleared = h
        .engine
        .set_game_folder(GAME_ID, new_dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(cleared, vec!["a", "b"]);
    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert!(gs.mods.is_empty());
    assert!(gs.backups.is_empty());
    assert_eq!(gs.deployed_root.as_deref(), Some(new_dir.path()));
    let cfg = h.cfg_store.load().await.unwrap();
    assert_eq!(
        cfg.game_folders.get(GAME_ID),
        Some(&new_dir.path().to_path_buf())
    );

    // Reset after deleting folder also clears orphaned mods/backups and deployed_root.
    let h2 = setup_harness().await;
    fs::write(h2.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
    h2.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    fs::remove_dir_all(&h2.game_path).expect("delete old game dir 2");

    let cleared = h2.engine.reset_game_folder(GAME_ID).await.unwrap();
    assert_eq!(cleared, vec!["a"]);
    let st2 = h2.state_store.load().await.unwrap();
    let gs2 = &st2.games[GAME_ID];
    assert!(gs2.mods.is_empty());
    assert!(gs2.backups.is_empty());
    assert!(gs2.deployed_root.is_none());
    let cfg2 = h2.cfg_store.load().await.unwrap();
    assert!(!cfg2.game_folders.contains_key(GAME_ID));
}

#[tokio::test]
async fn set_game_folder_blocks_when_old_folder_exists_even_without_exe() {
    let h = setup_harness().await;
    let other_dir = TempDir::new().expect("other dir");
    fs::write(other_dir.path().join(GAME_EXE), b"exe").expect("write exe");

    let zip = make_zip(&[("BepInEx/plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &zip,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    fs::remove_file(h.game_path.join(GAME_EXE)).expect("delete only exe");

    let err = h
        .engine
        .set_game_folder(GAME_ID, other_dir.path().to_path_buf())
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::EnabledModsExist { .. }),
        "got {err:?}"
    );
    let err = h.engine.reset_game_folder(GAME_ID).await.unwrap_err();
    assert!(
        matches!(err, AppError::EnabledModsExist { .. }),
        "got {err:?}"
    );
}

#[tokio::test]
async fn disable_and_uninstall_succeed_when_game_folder_deleted() {
    let z_base = make_zip(&[
        ("winhttp.dll", b"modded-base"),
        ("BepInEx/core/base.dll", b"base"),
    ]);
    let z_child = make_zip(&[("BepInEx/plugins/child.dll", b"child")]);
    let z_off = make_zip(&[("BepInEx/plugins/off.dll", b"off")]);
    let srv = start_server(vec![
        ("/base.zip".into(), z_base.clone()),
        ("/child.zip".into(), z_child.clone()),
        ("/off.zip".into(), z_off.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "base",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/base.zip", srv.addr),
                &z_base,
                vec![],
            ),
            make_archive_mod(
                "child",
                "1.0.0",
                Some("plugin"),
                vec!["base"],
                format!("http://{}/child.zip", srv.addr),
                &z_child,
                vec![],
            ),
            make_archive_mod(
                "off",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/off.zip", srv.addr),
                &z_off,
                vec![],
            ),
        ],
    };

    // disable_mod with deleted game folder clears target + cascaded dependents + unshared backups.
    let h1 = setup_harness().await;
    fs::write(h1.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
    h1.engine
        .install_mod(&cat, GAME_ID, "child", CancellationToken::new())
        .await
        .unwrap();
    fs::remove_dir_all(&h1.game_path).expect("delete game dir");

    let disabled = h1
        .engine
        .disable_mod(GAME_ID, "base", true, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(disabled, vec!["child", "base"]);
    assert!(!h1.game_path.exists());
    let st1 = h1.state_store.load().await.unwrap();
    assert!(st1.games[GAME_ID].mods.is_empty());
    assert!(st1.games[GAME_ID].backups.is_empty());

    // uninstall_mod with deleted game folder clears enabled & disabled mods + unshared backups.
    let h2 = setup_harness().await;
    fs::write(h2.game_path.join("winhttp.dll"), b"vanilla").expect("write vanilla");
    h2.engine
        .install_mod(&cat, GAME_ID, "base", CancellationToken::new())
        .await
        .unwrap();
    h2.engine
        .install_mod(&cat, GAME_ID, "off", CancellationToken::new())
        .await
        .unwrap();
    h2.engine
        .disable_mod(GAME_ID, "off", false, CancellationToken::new())
        .await
        .unwrap();
    fs::remove_dir_all(&h2.game_path).expect("delete game dir");

    h2.engine
        .uninstall_mod(GAME_ID, "base", false, false, CancellationToken::new())
        .await
        .unwrap();
    let st2 = h2.state_store.load().await.unwrap();
    assert!(!st2.games[GAME_ID].mods.contains_key("base"));
    assert!(st2.games[GAME_ID].backups.is_empty());
    assert!(st2.games[GAME_ID].mods.contains_key("off"));

    h2.engine
        .uninstall_mod(GAME_ID, "off", false, false, CancellationToken::new())
        .await
        .unwrap();
    assert!(!h2.game_path.exists());
    let st2 = h2.state_store.load().await.unwrap();
    assert!(st2.games[GAME_ID].mods.is_empty());
    assert!(st2.games[GAME_ID].backups.is_empty());
}

#[tokio::test]
async fn disable_mod_missing_deployed_file_restores_backup_or_prunes_stale() {
    let zip = make_zip(&[
        ("winhttp.dll", b"modded-win"),
        ("BepInEx/plugins/a.dll", b"a"),
    ]);
    let srv = start_server(vec![("/a.zip".into(), zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &zip,
            vec![],
        )],
    };

    // Case 1: folder exists (even without exe), deployed file deleted, .bak exists -> restore backup.
    let h1 = setup_harness().await;
    fs::write(h1.game_path.join("winhttp.dll"), b"vanilla-win").expect("write vanilla");
    h1.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    let bak_file = h1.state_store.load().await.unwrap().games[GAME_ID].backups
        [&normalize_path_key("winhttp.dll")]
        .backup_file
        .clone();
    let bak_path = backups_dir(&h1.game_path).join(&bak_file);
    assert!(bak_path.exists());

    fs::remove_file(h1.game_path.join(GAME_EXE)).expect("delete exe");
    fs::remove_file(h1.game_path.join("winhttp.dll")).expect("delete deployed winhttp");

    h1.engine
        .disable_mod(GAME_ID, "a", false, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        fs::read(h1.game_path.join("winhttp.dll")).unwrap(),
        b"vanilla-win"
    );
    assert!(!bak_path.exists());
    let st1 = h1.state_store.load().await.unwrap();
    assert!(st1.games[GAME_ID].mods.contains_key("a"));
    assert!(!st1.games[GAME_ID].mods["a"].enabled);
    assert!(st1.games[GAME_ID].backups.is_empty());

    // Case 2: folder exists, deployed file AND .bak both deleted -> prune stale backup record.
    let h2 = setup_harness().await;
    fs::write(h2.game_path.join("winhttp.dll"), b"vanilla-win").expect("write vanilla");
    h2.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    let bak_file2 = h2.state_store.load().await.unwrap().games[GAME_ID].backups
        [&normalize_path_key("winhttp.dll")]
        .backup_file
        .clone();
    let bak_path2 = backups_dir(&h2.game_path).join(&bak_file2);
    fs::remove_file(h2.game_path.join("winhttp.dll")).expect("delete deployed winhttp");
    fs::remove_file(&bak_path2).expect("delete bak");

    h2.engine
        .disable_mod(GAME_ID, "a", false, CancellationToken::new())
        .await
        .unwrap();
    assert!(!h2.game_path.join("winhttp.dll").exists());
    let st2 = h2.state_store.load().await.unwrap();
    assert!(st2.games[GAME_ID].mods.contains_key("a"));
    assert!(!st2.games[GAME_ID].mods["a"].enabled);
    assert!(st2.games[GAME_ID].backups.is_empty());
}

#[tokio::test]
async fn successful_and_failed_install_remove_empty_tmp_dir() {
    let h = setup_harness().await;
    let good_zip = make_zip(&[("plugins/ok.dll", b"ok-bytes")]);
    let bad_zip = b"not-a-valid-zip-archive".to_vec();
    let srv = start_server(vec![
        ("/ok.zip".into(), good_zip.clone()),
        ("/bad.zip".into(), bad_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "tmp-clean".into(),
        catalog_name: "Tmp Clean".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "ok-mod",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/ok.zip", srv.addr),
                &good_zip,
                vec![],
            ),
            make_archive_mod(
                "bad-mod",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/bad.zip", srv.addr),
                &bad_zip,
                vec![],
            ),
        ],
    };

    let tmp_dir = rainstaller_dir(&h.game_path).join("tmp");

    h.engine
        .install_mod(&cat, GAME_ID, "ok-mod", CancellationToken::new())
        .await
        .expect("valid install succeeds");
    assert!(
        !tmp_dir.exists(),
        "empty .rainstaller/tmp must be removed after successful install"
    );

    let err = h
        .engine
        .install_mod(&cat, GAME_ID, "bad-mod", CancellationToken::new())
        .await
        .expect_err("corrupt archive must fail extract");
    assert!(matches!(err, AppError::Archive(_)), "got {err:?}");
    assert!(
        !tmp_dir.exists(),
        "empty .rainstaller/tmp must be removed after failed extract"
    );
}

#[tokio::test]
async fn disable_all_mods_stashes_in_reverse_topo_order_and_saves_snapshot() {
    let h = setup_harness().await;
    let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
    let lib_zip = make_zip(&[("plugins/lib.dll", b"lib")]);
    let plug_zip = make_zip(&[("plugins/plug.dll", b"plug")]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/lib.zip".into(), lib_zip.clone()),
        ("/plug.zip".into(), plug_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla".into(),
        catalog_name: "Vanilla".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "lib",
                "1.0.0",
                Some("library"),
                vec!["fw"],
                format!("http://{}/lib.zip", srv.addr),
                &lib_zip,
                vec![],
            ),
            make_archive_mod(
                "plug",
                "1.0.0",
                Some("plugin"),
                vec!["lib"],
                format!("http://{}/plug.zip", srv.addr),
                &plug_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "plug", CancellationToken::new())
        .await
        .expect("install chain");
    assert!(h.game_path.join("core/fw.dll").exists());
    assert!(h.game_path.join("plugins/lib.dll").exists());
    assert!(h.game_path.join("plugins/plug.dll").exists());

    let disabled = h
        .engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable_all_mods");
    assert_eq!(disabled, vec!["plug", "lib", "fw"]);

    assert!(!h.game_path.join("core/fw.dll").exists());
    assert!(!h.game_path.join("plugins/lib.dll").exists());
    assert!(!h.game_path.join("plugins/plug.dll").exists());

    let st = h.state_store.load().await.expect("load state");
    let gs = &st.games[GAME_ID];
    assert!(gs.mods.values().all(|m| !m.enabled));
    let snap_set: HashSet<&str> = gs.vanilla_snapshot.iter().map(String::as_str).collect();
    assert_eq!(snap_set, HashSet::from(["fw", "lib", "plug"]));
}

#[tokio::test]
async fn disable_all_mods_when_none_enabled_preserves_existing_snapshot() {
    let h = setup_harness().await;
    let mod_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), mod_zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla-noop".into(),
        catalog_name: "Vanilla Noop".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &mod_zip,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install");
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("first disable_all");

    let second = h
        .engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("second disable_all must be no-op");
    assert!(second.is_empty());

    let st = h.state_store.load().await.expect("load state");
    assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["a"]);
}

#[tokio::test]
async fn restore_vanilla_snapshot_enables_in_topo_order_skips_uninstalled_and_clears_snapshot() {
    let h = setup_harness().await;
    let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
    let lib_zip = make_zip(&[("plugins/lib.dll", b"lib")]);
    let plug_zip = make_zip(&[("plugins/plug.dll", b"plug")]);
    let solo_zip = make_zip(&[("plugins/solo.dll", b"solo")]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/lib.zip".into(), lib_zip.clone()),
        ("/plug.zip".into(), plug_zip.clone()),
        ("/solo.zip".into(), solo_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla-restore".into(),
        catalog_name: "Vanilla Restore".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "lib",
                "1.0.0",
                Some("library"),
                vec!["fw"],
                format!("http://{}/lib.zip", srv.addr),
                &lib_zip,
                vec![],
            ),
            make_archive_mod(
                "plug",
                "1.0.0",
                Some("plugin"),
                vec!["lib"],
                format!("http://{}/plug.zip", srv.addr),
                &plug_zip,
                vec![],
            ),
            make_archive_mod(
                "solo",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/solo.zip", srv.addr),
                &solo_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "plug", CancellationToken::new())
        .await
        .expect("install chain");
    h.engine
        .install_mod(&cat, GAME_ID, "solo", CancellationToken::new())
        .await
        .expect("install solo");
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable all");

    // Simulate a stale/uninstalled entry remaining in vanilla_snapshot plus an uninstalled mod.
    h.engine
        .uninstall_mod(GAME_ID, "solo", false, false, CancellationToken::new())
        .await
        .expect("uninstall solo");
    h.state_store
        .update(|s| {
            s.ensure_game(GAME_ID)
                .vanilla_snapshot
                .push("ghost-uninstalled".into());
            Ok(())
        })
        .await
        .expect("inject ghost");

    let restored = h
        .engine
        .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
        .await
        .expect("restore snapshot");
    assert_eq!(restored, vec!["fw", "lib", "plug"]);

    assert!(h.game_path.join("core/fw.dll").exists());
    assert!(h.game_path.join("plugins/lib.dll").exists());
    assert!(h.game_path.join("plugins/plug.dll").exists());

    let st = h.state_store.load().await.expect("load state");
    let gs = &st.games[GAME_ID];
    assert!(gs.vanilla_snapshot.is_empty());
    assert!(gs.mods["fw"].enabled);
    assert!(gs.mods["lib"].enabled);
    assert!(gs.mods["plug"].enabled);
}

#[tokio::test]
async fn manual_enable_uninstall_and_folder_change_maintain_vanilla_snapshot() {
    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
    let srv = start_server(vec![
        ("/a.zip".into(), a_zip.clone()),
        ("/b.zip".into(), b_zip.clone()),
    ])
    .await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla-hygiene".into(),
        catalog_name: "Vanilla Hygiene".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/a.zip", srv.addr),
                &a_zip,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec![],
                format!("http://{}/b.zip", srv.addr),
                &b_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    h.engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect("install b");

    // 1. Uninstall prunes only that mod from vanilla_snapshot.
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable all");
    h.engine
        .uninstall_mod(GAME_ID, "a", false, false, CancellationToken::new())
        .await
        .expect("uninstall a");
    let st = h.state_store.load().await.expect("state after uninstall a");
    assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["b"]);

    // 2. Manual enable clears vanilla_snapshot.
    h.engine
        .enable_mod(Some(&cat), GAME_ID, "b", false, CancellationToken::new())
        .await
        .expect("manual enable b");
    let st = h.state_store.load().await.expect("state after enable b");
    assert!(st.games[GAME_ID].vanilla_snapshot.is_empty());

    // 3. set_game_folder clears vanilla_snapshot.
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable all again");
    assert_eq!(
        h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
        vec!["b"]
    );
    let alt_dir = TempDir::new().expect("alt game dir");
    h.engine
        .set_game_folder(GAME_ID, alt_dir.path().to_path_buf())
        .await
        .expect("set_game_folder");
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );

    // 4. reset_game_folder clears vanilla_snapshot.
    h.state_store
        .update(|s| {
            s.ensure_game(GAME_ID).vanilla_snapshot = vec!["b".into()];
            Ok(())
        })
        .await
        .expect("seed snapshot");
    h.engine
        .reset_game_folder(GAME_ID)
        .await
        .expect("reset_game_folder");
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );
}

#[tokio::test]
async fn restore_vanilla_snapshot_enforces_guards_and_preserves_snapshot_on_error() {
    let h = setup_harness().await;
    let fw_zip = make_zip(&[("core/fw.dll", b"fw")]);
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
    let srv = start_server(vec![
        ("/fw.zip".into(), fw_zip.clone()),
        ("/a.zip".into(), a_zip.clone()),
        ("/b.zip".into(), b_zip.clone()),
    ])
    .await;
    let mut cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla-guards".into(),
        catalog_name: "Vanilla Guards".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![
            make_archive_mod(
                "fw",
                "1.0.0",
                Some("framework"),
                vec![],
                format!("http://{}/fw.zip", srv.addr),
                &fw_zip,
                vec![],
            ),
            make_archive_mod(
                "a",
                "1.0.0",
                Some("plugin"),
                vec!["fw"],
                format!("http://{}/a.zip", srv.addr),
                &a_zip,
                vec![],
            ),
            make_archive_mod(
                "b",
                "1.0.0",
                Some("plugin"),
                vec!["fw"],
                format!("http://{}/b.zip", srv.addr),
                &b_zip,
                vec![],
            ),
        ],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    h.engine
        .install_mod(&cat, GAME_ID, "b", CancellationToken::new())
        .await
        .expect("install b");
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable all");

    // 1. Symmetric conflict added in updated catalog blames the conflicting mod (not fw/game_id).
    cat.mods[1].conflicts = vec!["b".into()];
    let err = h
        .engine
        .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
        .await
        .expect_err("conflicting snapshot must fail");
    assert!(
        matches!(
            err,
            AppError::ModConflict {
                ref mod_id,
                ref conflict_ids
            } if mod_id == "a" && conflict_ids == &vec!["b".to_string()]
        ),
        "got {err:?}"
    );
    assert_eq!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .len(),
        3,
        "snapshot must remain intact after failed restore"
    );
    cat.mods[1].conflicts.clear();

    // 2. minAppVersion guard rejects restore and preserves snapshot.
    cat.mods[2].requires_app_update = true;
    cat.mods[2].min_app_version = Some("9.9.9".into());
    let err = h
        .engine
        .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
        .await
        .expect_err("minAppVersion guard must reject");
    assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");
    cat.mods[2].requires_app_update = false;
    cat.mods[2].min_app_version = None;

    // 3. Missing disabled payload fails atomically and preserves snapshot.
    let b_disabled = disabled_mod_dir(&h.game_path, "b").join("plugins/b.dll");
    fs::remove_file(&b_disabled).expect("remove disabled payload");
    let err = h
        .engine
        .restore_vanilla_snapshot(Some(&cat), GAME_ID, CancellationToken::new())
        .await
        .expect_err("missing payload must fail");
    assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");
    assert!(
        !h.game_path.join("core/fw.dll").exists(),
        "failed restore must not partially deploy fw"
    );
    assert_eq!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .len(),
        3
    );
}

#[tokio::test]
async fn disable_all_mods_on_deleted_folder_clears_orphans_and_snapshot() {
    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
    let cat = Catalog {
        schema_version: 2,
        catalog_id: "vanilla-deleted".into(),
        catalog_name: "Vanilla Deleted".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods: vec![make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv.addr),
            &a_zip,
            vec![],
        )],
    };

    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    fs::remove_dir_all(&h.game_path).expect("delete game folder");

    let cleared = h
        .engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable_all on missing folder clears orphans");
    assert_eq!(cleared, vec!["a"]);
    let st = h.state_store.load().await.expect("load state");
    let gs = &st.games[GAME_ID];
    assert!(gs.mods.is_empty());
    assert!(gs.vanilla_snapshot.is_empty());
}

fn make_loadout_catalog(mods: Vec<Mod>) -> Catalog {
    Catalog {
        schema_version: 2,
        catalog_id: "loadout-test".into(),
        catalog_name: "Loadout Test".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        min_app_version: None,
        games: vec![base_game()],
        mods,
    }
}

#[tokio::test]
async fn apply_loadout_full_flow_preserves_extras_and_orders_ops() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let extra_base_zip = make_zip(&[("plugins/extra_base.dll", b"eb")]);
    let extra_dep_zip = make_zip(&[("plugins/extra_dep.dll", b"ed")]);
    let miss_base_zip = make_zip(&[("plugins/miss_base.dll", b"mb")]);
    let miss_plugin_zip = make_zip(&[("plugins/miss_plugin.dll", b"mp")]);
    let upd_on_v1 = make_zip(&[("plugins/upd_on.dll", b"uon-v1")]);
    let upd_on_v2 = make_zip(&[("plugins/upd_on.dll", b"uon-v2")]);
    let upd_off_v1 = make_zip(&[("plugins/upd_off.dll", b"uoff-v1")]);
    let upd_off_v2 = make_zip(&[("plugins/upd_off.dll", b"uoff-v2")]);
    let cur_off_zip = make_zip(&[("plugins/cur_off.dll", b"coff")]);
    let cur_on_zip = make_zip(&[("plugins/cur_on.dll", b"con")]);

    let srv = start_server(vec![
        ("/extra_base.zip".into(), extra_base_zip.clone()),
        ("/extra_dep.zip".into(), extra_dep_zip.clone()),
        ("/miss_base.zip".into(), miss_base_zip.clone()),
        ("/miss_plugin.zip".into(), miss_plugin_zip.clone()),
        ("/upd_on_v1.zip".into(), upd_on_v1.clone()),
        ("/upd_on_v2.zip".into(), upd_on_v2.clone()),
        ("/upd_off_v1.zip".into(), upd_off_v1.clone()),
        ("/upd_off_v2.zip".into(), upd_off_v2.clone()),
        ("/cur_off.zip".into(), cur_off_zip.clone()),
        ("/cur_on.zip".into(), cur_on_zip.clone()),
    ])
    .await;

    let url = |p: &str| format!("http://{}{p}", srv.addr);
    let cat_v1 = make_loadout_catalog(vec![
        make_archive_mod(
            "extra_base",
            "1.0.0",
            Some("framework"),
            vec![],
            url("/extra_base.zip"),
            &extra_base_zip,
            vec![],
        ),
        make_archive_mod(
            "extra_dep",
            "1.0.0",
            Some("plugin"),
            vec!["extra_base"],
            url("/extra_dep.zip"),
            &extra_dep_zip,
            vec![],
        ),
        make_archive_mod(
            "upd_on",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/upd_on_v1.zip"),
            &upd_on_v1,
            vec![],
        ),
        make_archive_mod(
            "upd_off",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/upd_off_v1.zip"),
            &upd_off_v1,
            vec![],
        ),
        make_archive_mod(
            "cur_off",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/cur_off.zip"),
            &cur_off_zip,
            vec![],
        ),
        make_archive_mod(
            "cur_on",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/cur_on.zip"),
            &cur_on_zip,
            vec![],
        ),
    ]);

    for id in ["extra_dep", "upd_on", "upd_off", "cur_off", "cur_on"] {
        h.engine
            .install_mod(&cat_v1, GAME_ID, id, CancellationToken::new())
            .await
            .unwrap_or_else(|e| panic!("install {id}: {e}"));
    }
    for id in ["upd_off", "cur_off"] {
        h.engine
            .disable_mod(GAME_ID, id, false, CancellationToken::new())
            .await
            .unwrap_or_else(|e| panic!("disable {id}: {e}"));
    }

    let cat_v2 = make_loadout_catalog(vec![
        make_archive_mod(
            "miss_base",
            "1.0.0",
            Some("framework"),
            vec![],
            url("/miss_base.zip"),
            &miss_base_zip,
            vec![],
        ),
        make_archive_mod(
            "miss_plugin",
            "1.0.0",
            Some("plugin"),
            vec!["miss_base"],
            url("/miss_plugin.zip"),
            &miss_plugin_zip,
            vec![],
        ),
        make_archive_mod(
            "upd_on",
            "2.0.0",
            Some("plugin"),
            vec![],
            url("/upd_on_v2.zip"),
            &upd_on_v2,
            vec![],
        ),
        make_archive_mod(
            "upd_off",
            "2.0.0",
            Some("plugin"),
            vec![],
            url("/upd_off_v2.zip"),
            &upd_off_v2,
            vec![],
        ),
        make_archive_mod(
            "cur_off",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/cur_off.zip"),
            &cur_off_zip,
            vec![],
        ),
        make_archive_mod(
            "cur_on",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/cur_on.zip"),
            &cur_on_zip,
            vec![],
        ),
    ]);

    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec![
            "miss_plugin".into(),
            "upd_on".into(),
            "upd_off".into(),
            "cur_off".into(),
            "cur_on".into(),
        ],
    };
    let state = h.state_store.load().await.expect("load state");
    let plan = plan_loadout(&code, &cat_v2, &state, false);
    assert!(plan.can_apply());

    let mut rx = h.engine.subscribe_events();
    let res = h
        .engine
        .apply_loadout(&cat_v2, &plan, CancellationToken::new())
        .await
        .expect("apply_loadout");

    assert_eq!(res.disabled, vec!["extra_dep", "extra_base"]);
    assert_eq!(res.installed, vec!["miss_base", "miss_plugin"]);
    assert_eq!(res.updated, vec!["upd_off", "upd_on"]);
    assert_eq!(res.enabled, vec!["cur_off"]);

    let mut saw_done = false;
    let mut saw_state = false;
    while let Ok(ev) = rx.try_recv() {
        match ev {
            CoreEvent::LoadoutProgress { stage, .. } if stage == "done" => saw_done = true,
            CoreEvent::StateChanged { game_id } if game_id == GAME_ID => saw_state = true,
            _ => {}
        }
    }
    assert!(saw_done, "expected done LoadoutProgress event");
    assert!(saw_state, "expected StateChanged event");

    let after = h.state_store.load().await.expect("state after");
    let gs = &after.games[GAME_ID];
    // Zero mods uninstalled: disabled extras remain in state with enabled == false.
    for extra in ["extra_base", "extra_dep"] {
        let m = gs.mods.get(extra).expect("extra must not be uninstalled");
        assert!(!m.enabled, "{extra} should be disabled");
    }
    for target in ["miss_base", "miss_plugin", "cur_off", "cur_on"] {
        assert!(gs.mods[target].enabled, "{target} should be enabled");
    }
    for updated in ["upd_on", "upd_off"] {
        assert_eq!(gs.mods[updated].version, "2.0.0");
        assert!(gs.mods[updated].enabled, "{updated} should be enabled");
    }
    assert_eq!(
        fs::read(h.game_path.join("plugins/upd_on.dll")).expect("upd_on"),
        b"uon-v2"
    );
    assert_eq!(
        fs::read(h.game_path.join("plugins/upd_off.dll")).expect("upd_off"),
        b"uoff-v2"
    );
    assert!(!h.game_path.join("plugins/extra_dep.dll").exists());
    assert!(!h.game_path.join("plugins/extra_base.dll").exists());
    assert_tmp_clean(&h.game_path);

    let re_plan = plan_loadout(&code, &cat_v2, &after, false);
    assert_eq!(re_plan.change_count(), 0);
}

#[tokio::test]
async fn apply_loadout_keep_extra_mods_disables_only_conflicts_and_dependents() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let keep_zip = make_zip(&[("plugins/keep.dll", b"keep")]);
    let bad_zip = make_zip(&[("plugins/bad.dll", b"bad")]);
    let child_zip = make_zip(&[("plugins/child.dll", b"child")]);
    let target_zip = make_zip(&[("plugins/target.dll", b"target")]);

    let srv = start_server(vec![
        ("/keep.zip".into(), keep_zip.clone()),
        ("/bad.zip".into(), bad_zip.clone()),
        ("/child.zip".into(), child_zip.clone()),
        ("/target.zip".into(), target_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);

    let mut target_mod = make_archive_mod(
        "target",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/target.zip"),
        &target_zip,
        vec![],
    );
    target_mod.conflicts = vec!["bad_extra".into()];
    let mut bad_mod = make_archive_mod(
        "bad_extra",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/bad.zip"),
        &bad_zip,
        vec![],
    );
    bad_mod.conflicts = vec!["target".into()];

    let cat = make_loadout_catalog(vec![
        make_archive_mod(
            "keep_me",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/keep.zip"),
            &keep_zip,
            vec![],
        ),
        bad_mod,
        make_archive_mod(
            "bad_child",
            "1.0.0",
            Some("plugin"),
            vec!["bad_extra"],
            url("/child.zip"),
            &child_zip,
            vec![],
        ),
        target_mod,
    ]);

    h.engine
        .install_mod(&cat, GAME_ID, "keep_me", CancellationToken::new())
        .await
        .expect("install keep_me");
    h.engine
        .install_mod(&cat, GAME_ID, "bad_child", CancellationToken::new())
        .await
        .expect("install bad_child");

    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["target".into()],
    };
    let state = h.state_store.load().await.expect("load state");
    let plan = plan_loadout(&code, &cat, &state, true);
    let res = h
        .engine
        .apply_loadout(&cat, &plan, CancellationToken::new())
        .await
        .expect("apply_loadout keep_extra");

    assert_eq!(res.disabled, vec!["bad_child", "bad_extra"]);
    assert_eq!(res.installed, vec!["target"]);

    let gs = &h.state_store.load().await.expect("state").games[GAME_ID];
    assert!(gs.mods["keep_me"].enabled);
    assert!(!gs.mods["bad_extra"].enabled);
    assert!(!gs.mods["bad_child"].enabled);
    assert!(gs.mods["target"].enabled);
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn apply_loadout_missing_game_folder_fails_before_mutating_state() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    // Case A: unset folder.
    let h_unset = setup_harness().await;
    let mut cfg = h_unset.cfg_store.load().await.expect("load cfg");
    cfg.game_folders.clear();
    h_unset.cfg_store.save(&cfg).await.expect("save cfg");

    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
    let cat = make_loadout_catalog(vec![make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a.zip", srv.addr),
        &a_zip,
        vec![],
    )]);
    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into()],
    };
    let plan = plan_loadout(
        &code,
        &cat,
        &h_unset.state_store.load().await.unwrap(),
        false,
    );
    let err = h_unset
        .engine
        .apply_loadout(&cat, &plan, CancellationToken::new())
        .await
        .expect_err("unset folder must fail");
    assert!(
        matches!(err, AppError::GameExeMissing { .. }),
        "got {err:?}"
    );
    assert!(h_unset.state_store.load().await.unwrap().games.is_empty());

    // Case B: previously deployed folder deleted from disk.
    let h_del = setup_harness().await;
    let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
    let srv2 = start_server(vec![
        ("/a.zip".into(), a_zip.clone()),
        ("/extra.zip".into(), extra_zip.clone()),
    ])
    .await;
    let cat2 = make_loadout_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", srv2.addr),
            &a_zip,
            vec![],
        ),
        make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/extra.zip", srv2.addr),
            &extra_zip,
            vec![],
        ),
    ]);
    h_del
        .engine
        .install_mod(&cat2, GAME_ID, "extra", CancellationToken::new())
        .await
        .expect("install extra");
    h_del
        .state_store
        .update(|s| {
            s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
            Ok(())
        })
        .await
        .expect("seed snap");
    let plan2 = plan_loadout(
        &code,
        &cat2,
        &h_del.state_store.load().await.unwrap(),
        false,
    );
    fs::remove_dir_all(&h_del.game_path).expect("delete game folder");

    let err = h_del
        .engine
        .apply_loadout(&cat2, &plan2, CancellationToken::new())
        .await
        .expect_err("deleted folder must fail");
    assert!(
        matches!(err, AppError::GameExeMissing { .. }),
        "got {err:?}"
    );
    let gs = &h_del.state_store.load().await.unwrap().games[GAME_ID];
    assert!(gs.mods["extra"].enabled, "extra must stay untouched");
    assert_eq!(gs.vanilla_snapshot, vec!["extra"]);
}

#[tokio::test]
async fn apply_loadout_clears_vanilla_snapshot_only_when_state_changes() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let a_v1 = make_zip(&[("plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("plugins/a.dll", b"a-v2")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
    let srv = start_server(vec![
        ("/a_v1.zip".into(), a_v1.clone()),
        ("/a_v2.zip".into(), a_v2.clone()),
        ("/b.zip".into(), b_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);
    let cat_v1 = make_loadout_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/a_v1.zip"),
            &a_v1,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/b.zip"),
            &b_zip,
            vec![],
        ),
    ]);
    let cat_v2 = make_loadout_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec![],
            url("/a_v2.zip"),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/b.zip"),
            &b_zip,
            vec![],
        ),
    ]);

    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");
    h.engine
        .install_mod(&cat_v1, GAME_ID, "b", CancellationToken::new())
        .await
        .expect("install b");

    let seed_snap = |snap: Vec<&str>| {
        let ss = h.state_store.clone();
        let snap: Vec<String> = snap.into_iter().map(str::to_string).collect();
        async move {
            ss.update(move |s| {
                s.ensure_game(GAME_ID).vanilla_snapshot = snap;
                Ok(())
            })
            .await
            .expect("seed snap");
        }
    };

    // 1. No-op apply (change_count == 0) preserves vanilla_snapshot.
    seed_snap(vec!["a", "b"]).await;
    let noop_code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into(), "b".into()],
    };
    let noop_plan = plan_loadout(
        &noop_code,
        &cat_v1,
        &h.state_store.load().await.unwrap(),
        false,
    );
    assert_eq!(noop_plan.change_count(), 0);
    h.engine
        .apply_loadout(&cat_v1, &noop_plan, CancellationToken::new())
        .await
        .expect("noop apply");
    assert_eq!(
        h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
        vec!["a", "b"]
    );

    // 2. Disable-only apply clears vanilla_snapshot.
    let dis_code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into()],
    };
    let dis_plan = plan_loadout(
        &dis_code,
        &cat_v1,
        &h.state_store.load().await.unwrap(),
        false,
    );
    assert_eq!(dis_plan.disable.len(), 1);
    assert_eq!(dis_plan.change_count(), 1);
    let res = h
        .engine
        .apply_loadout(&cat_v1, &dis_plan, CancellationToken::new())
        .await
        .expect("disable-only apply");
    assert_eq!(res.disabled, vec!["b"]);
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );

    // 3. Update-only apply clears vanilla_snapshot.
    seed_snap(vec!["a"]).await;
    let upd_plan = plan_loadout(
        &dis_code,
        &cat_v2,
        &h.state_store.load().await.unwrap(),
        false,
    );
    assert_eq!(upd_plan.update_and_enable.len(), 1);
    assert_eq!(upd_plan.change_count(), 1);
    let res = h
        .engine
        .apply_loadout(&cat_v2, &upd_plan, CancellationToken::new())
        .await
        .expect("update-only apply");
    assert_eq!(res.updated, vec!["a"]);
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );

    // 4. Full apply clears vanilla_snapshot.
    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .expect("disable all");
    assert!(
        !h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );
    let full_plan = plan_loadout(
        &noop_code,
        &cat_v2,
        &h.state_store.load().await.unwrap(),
        false,
    );
    h.engine
        .apply_loadout(&cat_v2, &full_plan, CancellationToken::new())
        .await
        .expect("full apply");
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID]
            .vanilla_snapshot
            .is_empty()
    );
}

#[tokio::test]
async fn apply_loadout_cancel_mid_apply_is_clean_and_reapply_is_idempotent() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b")]);

    let fast_srv = start_server(vec![
        ("/extra.zip".into(), extra_zip.clone()),
        ("/a.zip".into(), a_zip.clone()),
        ("/b.zip".into(), b_zip.clone()),
    ])
    .await;
    let slow_srv = start_slow_server("/b.zip".into(), 256 * 1024, Duration::from_millis(25)).await;

    let cat_slow = make_loadout_catalog(vec![
        make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/extra.zip", fast_srv.addr),
            &extra_zip,
            vec![],
        ),
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", fast_srv.addr),
            &a_zip,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/b.zip", slow_srv.addr),
            &b_zip,
            vec![],
        ),
    ]);
    let cat_fast = make_loadout_catalog(vec![
        make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/extra.zip", fast_srv.addr),
            &extra_zip,
            vec![],
        ),
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a.zip", fast_srv.addr),
            &a_zip,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/b.zip", fast_srv.addr),
            &b_zip,
            vec![],
        ),
    ]);

    h.engine
        .install_mod(&cat_fast, GAME_ID, "extra", CancellationToken::new())
        .await
        .expect("install extra");
    h.state_store
        .update(|s| {
            s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
            Ok(())
        })
        .await
        .expect("seed snapshot");

    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into(), "b".into()],
    };
    let plan = plan_loadout(
        &code,
        &cat_slow,
        &h.state_store.load().await.unwrap(),
        false,
    );
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    let mut rx = h.engine.subscribe_events();
    let watcher = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if matches!(
                ev,
                CoreEvent::LoadoutProgress {
                    mod_id: Some(ref id),
                    ref stage,
                    ..
                } if id == "b" && stage == "installing"
            ) {
                cancel_trigger.cancel();
                break;
            }
        }
    });

    let err = h
        .engine
        .apply_loadout(&cat_slow, &plan, cancel)
        .await
        .expect_err("mid-apply cancel must fail");
    watcher.await.expect("watcher");
    assert!(matches!(err, AppError::Cancelled), "got {err:?}");
    assert_tmp_clean(&h.game_path);

    let mid = h.state_store.load().await.expect("mid state");
    let mid_gs = &mid.games[GAME_ID];
    assert!(!mid_gs.mods["extra"].enabled);
    assert!(mid_gs.mods["a"].enabled);
    assert!(!mid_gs.mods.contains_key("b"));
    assert!(
        mid_gs.vanilla_snapshot.is_empty(),
        "partial apply must clear vanilla_snapshot"
    );

    let re_plan = plan_loadout(&code, &cat_fast, &mid, false);
    assert_eq!(re_plan.install_and_enable, vec!["b"]);
    assert!(re_plan.disable.is_empty());
    let res = h
        .engine
        .apply_loadout(&cat_fast, &re_plan, CancellationToken::new())
        .await
        .expect("re-apply after cancel");
    assert_eq!(res.installed, vec!["b"]);
    assert!(res.disabled.is_empty());

    let done_state = h.state_store.load().await.expect("done state");
    let done_plan = plan_loadout(&code, &cat_fast, &done_state, false);
    assert_eq!(done_plan.change_count(), 0);
    assert!(!done_state.games[GAME_ID].mods["extra"].enabled);
    assert!(done_state.games[GAME_ID].mods["a"].enabled);
    assert!(done_state.games[GAME_ID].mods["b"].enabled);
}

#[tokio::test]
async fn apply_loadout_rejects_blocker_plans_before_touching_disk() {
    use crate::loadout::{LoadoutCode, LoadoutConflictPair, LoadoutUnsupportedItem, plan_loadout};

    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
    let cat = make_loadout_catalog(vec![make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a.zip", srv.addr),
        &a_zip,
        vec![],
    )]);

    h.state_store
        .update(|s| {
            s.ensure_game(GAME_ID).vanilla_snapshot = vec!["sentinel".into()];
            Ok(())
        })
        .await
        .expect("seed sentinel");

    let base_plan = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        },
        &cat,
        &h.state_store.load().await.unwrap(),
        false,
    );

    let mut conflict_plan = base_plan.clone();
    conflict_plan.internal_conflicts = vec![LoadoutConflictPair {
        mod_a: "a".into(),
        mod_b: "b".into(),
    }];
    let err = h
        .engine
        .apply_loadout(&cat, &conflict_plan, CancellationToken::new())
        .await
        .expect_err("internal_conflicts must fail");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

    let mut unsupported_plan = base_plan.clone();
    unsupported_plan.unsupported_targets = vec![LoadoutUnsupportedItem {
        mod_id: "a".into(),
        reason: "unsupported strategy".into(),
    }];
    let err = h
        .engine
        .apply_loadout(&cat, &unsupported_plan, CancellationToken::new())
        .await
        .expect_err("unsupported_targets must fail");
    assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

    let mut no_game_plan = base_plan.clone();
    no_game_plan.game_in_catalog = false;
    let err = h
        .engine
        .apply_loadout(&cat, &no_game_plan, CancellationToken::new())
        .await
        .expect_err("!game_in_catalog must fail");
    assert!(matches!(err, AppError::NotFound { .. }), "got {err:?}");

    let mut empty_targets_plan = base_plan;
    empty_targets_plan.target_mod_ids.clear();
    let err = h
        .engine
        .apply_loadout(&cat, &empty_targets_plan, CancellationToken::new())
        .await
        .expect_err("empty target_mod_ids must fail");
    assert!(matches!(err, AppError::Validation { .. }), "got {err:?}");

    assert!(!h.game_path.join("plugins/a.dll").exists());
    assert_eq!(
        h.state_store.load().await.unwrap().games[GAME_ID].vanilla_snapshot,
        vec!["sentinel"]
    );
}

#[tokio::test]
async fn apply_loadout_rejects_stale_plan_after_catalog_marks_target_unsupported() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![
        ("/extra.zip".into(), extra_zip.clone()),
        ("/a.zip".into(), a_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);
    let cat = make_loadout_catalog(vec![
        make_archive_mod(
            "extra",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/extra.zip"),
            &extra_zip,
            vec![],
        ),
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/a.zip"),
            &a_zip,
            vec![],
        ),
    ]);

    h.engine
        .install_mod(&cat, GAME_ID, "extra", CancellationToken::new())
        .await
        .expect("install extra");
    h.state_store
        .update(|s| {
            s.ensure_game(GAME_ID).vanilla_snapshot = vec!["extra".into()];
            Ok(())
        })
        .await
        .expect("seed snapshot");

    let plan = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        },
        &cat,
        &h.state_store.load().await.unwrap(),
        false,
    );
    assert!(plan.can_apply());
    assert_eq!(plan.disable.len(), 1);
    assert!(plan.unsupported_targets.is_empty());

    let mut cat_unsupported = cat.clone();
    cat_unsupported.mods[1].unsupported_strategy = true;
    let err = h
        .engine
        .apply_loadout(&cat_unsupported, &plan, CancellationToken::new())
        .await
        .expect_err("stale plan with unsupported_strategy must fail before disabling");
    assert!(
        matches!(err, AppError::Validation { ref message, .. } if message.contains("unsupported install strategy")),
        "got {err:?}"
    );
    let gs = &h.state_store.load().await.unwrap().games[GAME_ID];
    assert!(gs.mods["extra"].enabled);
    assert!(!h.game_path.join("plugins/a.dll").exists());
    assert_eq!(gs.vanilla_snapshot, vec!["extra"]);

    let mut cat_min_app = cat;
    cat_min_app.mods[1].requires_app_update = true;
    cat_min_app.mods[1].min_app_version = Some("9.9.9".into());
    let err = h
        .engine
        .apply_loadout(&cat_min_app, &plan, CancellationToken::new())
        .await
        .expect_err("stale plan with requires_app_update must fail before disabling");
    assert!(
        matches!(err, AppError::Validation { ref message, .. } if message.contains("9.9.9")),
        "got {err:?}"
    );
    let gs = &h.state_store.load().await.unwrap().games[GAME_ID];
    assert!(gs.mods["extra"].enabled);
    assert!(!h.game_path.join("plugins/a.dll").exists());
    assert_eq!(gs.vanilla_snapshot, vec!["extra"]);
}

#[tokio::test]
async fn apply_loadout_upgrades_stale_conflict_edge_alongside_target_mod() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let a_v1_zip = make_zip(&[("plugins/a.dll", b"a-v1")]);
    let a_v2_zip = make_zip(&[("plugins/a.dll", b"a-v2")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b-v1")]);
    let srv = start_server(vec![
        ("/a_v1.zip".into(), a_v1_zip.clone()),
        ("/a_v2.zip".into(), a_v2_zip.clone()),
        ("/b.zip".into(), b_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);
    let mut a_v1 = make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/a_v1.zip"),
        &a_v1_zip,
        vec![],
    );
    a_v1.conflicts = vec!["b".into()];
    let cat_v1 = make_loadout_catalog(vec![
        a_v1,
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/b.zip"),
            &b_zip,
            vec![],
        ),
    ]);
    let cat_v2 = make_loadout_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec![],
            url("/a_v2.zip"),
            &a_v2_zip,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("plugin"),
            vec![],
            url("/b.zip"),
            &b_zip,
            vec![],
        ),
    ]);
    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into(), "b".into()],
    };

    // Case 1: A@v1 (enabled, conflicts: ["b"]) upgrades to A@v2 (conflicts: []) while B is newly installed.
    let h1 = setup_harness().await;
    h1.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a@v1");

    // Single-mod install outside apply_loadout must still reject stale installed conflict edges.
    let conflict_err = h1
        .engine
        .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
        .await
        .expect_err("single-mod install must keep respecting stale installed conflict edge");
    assert!(
        matches!(conflict_err, AppError::ModConflict { .. }),
        "expected ModConflict, got {conflict_err:?}"
    );

    let plan1 = plan_loadout(&code, &cat_v2, &h1.state_store.load().await.unwrap(), false);
    assert!(plan1.can_apply());
    assert!(plan1.internal_conflicts.is_empty());
    assert!(plan1.disable.is_empty());

    let res1 = h1
        .engine
        .apply_loadout(&cat_v2, &plan1, CancellationToken::new())
        .await
        .expect("apply_loadout must ignore stale conflict edge on upgraded target mod");
    assert_eq!(res1.updated, vec!["a"]);
    assert_eq!(res1.installed, vec!["b"]);
    let gs1 = &h1.state_store.load().await.unwrap().games[GAME_ID];
    assert_eq!(gs1.mods["a"].version, "2.0.0");
    assert!(gs1.mods["a"].enabled);
    assert!(gs1.mods["a"].conflicts.is_empty());
    assert!(gs1.mods["b"].enabled);
    assert!(h1.game_path.join("plugins/a.dll").exists());
    assert!(h1.game_path.join("plugins/b.dll").exists());

    // Case 2: Both A@v1 (with stale conflicts: ["b"]) and B@v1 are already installed & enabled.
    let h2 = setup_harness().await;
    h2.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a@v1");
    h2.engine
        .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
        .await
        .expect_err("sanity: stale conflict still blocks b");
    h2.state_store
        .update(|s| {
            s.ensure_game(GAME_ID)
                .mods
                .get_mut("a")
                .unwrap()
                .conflicts
                .clear();
            Ok(())
        })
        .await
        .expect("temporarily clear conflict to install b");
    h2.engine
        .install_mod(&cat_v2, GAME_ID, "b", CancellationToken::new())
        .await
        .expect("install b@v1");
    h2.state_store
        .update(|s| {
            s.ensure_game(GAME_ID).mods.get_mut("a").unwrap().conflicts = vec!["b".into()];
            Ok(())
        })
        .await
        .expect("restore stale conflict on installed a@v1");

    let plan2 = plan_loadout(&code, &cat_v2, &h2.state_store.load().await.unwrap(), false);
    assert!(plan2.can_apply());
    assert!(plan2.internal_conflicts.is_empty());
    assert!(plan2.disable.is_empty());

    let res2 = h2
        .engine
        .apply_loadout(&cat_v2, &plan2, CancellationToken::new())
        .await
        .expect("apply_loadout must succeed when both target mods are installed and enabled");
    assert_eq!(res2.updated, vec!["a"]);
    assert!(res2.installed.is_empty());
    let gs2 = &h2.state_store.load().await.unwrap().games[GAME_ID];
    assert_eq!(gs2.mods["a"].version, "2.0.0");
    assert!(gs2.mods["a"].enabled);
    assert!(gs2.mods["a"].conflicts.is_empty());
    assert!(gs2.mods["b"].enabled);
}

#[tokio::test]
async fn apply_loadout_deduplicates_plan_ids_and_emits_mod_names() {
    use crate::loadout::{LoadoutCode, LoadoutDisableItem, LoadoutDisableReason, plan_loadout};

    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
    let srv = start_server(vec![
        ("/a.zip".into(), a_zip.clone()),
        ("/extra.zip".into(), extra_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);

    let mut mod_a = make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/a.zip"),
        &a_zip,
        vec![],
    );
    mod_a.name = "Fancy Alpha".into();
    let mod_extra = make_archive_mod(
        "extra",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/extra.zip"),
        &extra_zip,
        vec![],
    );
    let cat = make_loadout_catalog(vec![mod_a, mod_extra]);

    h.engine
        .install_mod(&cat, GAME_ID, "extra", CancellationToken::new())
        .await
        .expect("install extra");

    let mut plan = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        },
        &cat,
        &h.state_store.load().await.unwrap(),
        false,
    );
    // Inject duplicate target & disable IDs into the plan.
    plan.target_mod_ids.push("a".into());
    plan.disable.push(LoadoutDisableItem {
        mod_id: "extra".into(),
        reason: LoadoutDisableReason::ExtraMod,
    });

    let mut rx = h.engine.subscribe_events();
    let res = h
        .engine
        .apply_loadout(&cat, &plan, CancellationToken::new())
        .await
        .expect("apply_loadout with duplicate IDs");

    assert_eq!(res.disabled, vec!["extra"]);
    assert_eq!(res.installed, vec!["a"]);

    let mut saw_named_install = false;
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::LoadoutProgress {
            stage,
            total,
            message,
            ..
        } = ev
            && stage == "installing"
        {
            assert_eq!(total, 2, "deduped plan must have 2 total steps");
            assert_eq!(message, "Installing Fancy Alpha");
            saw_named_install = true;
        }
    }
    assert!(
        saw_named_install,
        "expected installing progress with cm.name"
    );
}

#[tokio::test]
async fn apply_loadout_rejects_live_conflicts_under_lock_before_disabling() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let b_zip = make_zip(&[("plugins/b.dll", b"b")]);
    let extra_zip = make_zip(&[("plugins/extra.dll", b"extra")]);
    let srv = start_server(vec![
        ("/a.zip".into(), a_zip.clone()),
        ("/b.zip".into(), b_zip.clone()),
        ("/extra.zip".into(), extra_zip.clone()),
    ])
    .await;
    let url = |p: &str| format!("http://{}{p}", srv.addr);

    let base_a = make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/a.zip"),
        &a_zip,
        vec![],
    );
    let base_b = make_archive_mod(
        "b",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/b.zip"),
        &b_zip,
        vec![],
    );
    let base_extra = make_archive_mod(
        "extra",
        "1.0.0",
        Some("plugin"),
        vec![],
        url("/extra.zip"),
        &extra_zip,
        vec![],
    );
    let cat_clean = make_loadout_catalog(vec![base_a.clone(), base_b.clone(), base_extra.clone()]);

    h.engine
        .install_mod(&cat_clean, GAME_ID, "extra", CancellationToken::new())
        .await
        .expect("install extra");

    // Case 1: stale plan had no internal_conflicts, live catalog now marks a <-> b conflicting.
    let plan_ab = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into(), "b".into()],
        },
        &cat_clean,
        &h.state_store.load().await.unwrap(),
        false,
    );
    assert!(plan_ab.internal_conflicts.is_empty());
    assert_eq!(plan_ab.disable.len(), 1);

    let mut conflict_a = base_a.clone();
    conflict_a.conflicts = vec!["b".into()];
    let mut conflict_b = base_b.clone();
    conflict_b.conflicts = vec!["a".into()];
    let cat_internal = make_loadout_catalog(vec![conflict_a, conflict_b, base_extra.clone()]);

    let err = h
        .engine
        .apply_loadout(&cat_internal, &plan_ab, CancellationToken::new())
        .await
        .expect_err("live internal conflict must fail under lock");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");
    // Phase (a) must not have disabled `extra`.
    assert!(
        h.state_store.load().await.unwrap().games[GAME_ID].mods["extra"].enabled,
        "extra must remain enabled when lock-time internal conflict fails"
    );

    // Case 2: stale plan (keep_extra_mods: true) missed an extra enabled after planning that conflicts with `a`.
    let mut a_conflicts_extra = base_a;
    a_conflicts_extra.conflicts = vec!["extra".into()];
    let mut extra_conflicts_a = base_extra;
    extra_conflicts_a.conflicts = vec!["a".into()];
    let cat_extra_conflict =
        make_loadout_catalog(vec![a_conflicts_extra, base_b, extra_conflicts_a]);

    h.engine
        .disable_mod(GAME_ID, "extra", false, CancellationToken::new())
        .await
        .expect("disable extra before planning");
    let stale_plan = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["a".into()],
        },
        &cat_extra_conflict,
        &h.state_store.load().await.unwrap(),
        true,
    );
    assert!(stale_plan.disable.is_empty());

    // Re-enable `extra` after planning, before apply_loadout runs.
    h.engine
        .enable_mod(
            Some(&cat_extra_conflict),
            GAME_ID,
            "extra",
            false,
            CancellationToken::new(),
        )
        .await
        .expect("re-enable extra");
    let err = h
        .engine
        .apply_loadout(&cat_extra_conflict, &stale_plan, CancellationToken::new())
        .await
        .expect_err("newly-enabled conflicting extra must fail under lock");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");
    assert!(
        !h.state_store.load().await.unwrap().games[GAME_ID]
            .mods
            .contains_key("a")
    );
}

#[tokio::test]
async fn apply_loadout_emits_done_progress_on_both_noop_early_returns() {
    use crate::loadout::{LoadoutCode, plan_loadout};

    let h = setup_harness().await;
    let a_zip = make_zip(&[("plugins/a.dll", b"a")]);
    let srv = start_server(vec![("/a.zip".into(), a_zip.clone())]).await;
    let cat = make_loadout_catalog(vec![make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a.zip", srv.addr),
        &a_zip,
        vec![],
    )]);

    let code = LoadoutCode {
        game_id: GAME_ID.into(),
        mod_ids: vec!["a".into()],
    };
    // Plan built before install (non-empty change_count == 1).
    let stale_install_plan = plan_loadout(&code, &cat, &h.state_store.load().await.unwrap(), false);
    assert_eq!(stale_install_plan.change_count(), 1);

    // Install `a` so both no-op branches can be exercised.
    h.engine
        .install_mod(&cat, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("install a");

    // Early return 1: plan.change_count() == 0.
    let noop_plan = plan_loadout(&code, &cat, &h.state_store.load().await.unwrap(), false);
    assert_eq!(noop_plan.change_count(), 0);
    let mut rx1 = h.engine.subscribe_events();
    let res1 = h
        .engine
        .apply_loadout(&cat, &noop_plan, CancellationToken::new())
        .await
        .expect("noop apply");
    assert_eq!(res1, LoadoutApplyResult::default());
    let mut saw_done_1 = false;
    while let Ok(ev) = rx1.try_recv() {
        if matches!(ev, CoreEvent::LoadoutProgress { ref stage, step: 0, total: 0, .. } if stage == "done")
        {
            saw_done_1 = true;
        }
    }
    assert!(
        saw_done_1,
        "expected done LoadoutProgress on change_count == 0"
    );

    // Early return 2: stale non-empty plan where state already matches under lock.
    let mut rx2 = h.engine.subscribe_events();
    let res2 = h
        .engine
        .apply_loadout(&cat, &stale_install_plan, CancellationToken::new())
        .await
        .expect("stale noop apply");
    assert_eq!(res2, LoadoutApplyResult::default());
    let mut saw_done_2 = false;
    while let Ok(ev) = rx2.try_recv() {
        if matches!(ev, CoreEvent::LoadoutProgress { ref stage, step: 0, total: 0, .. } if stage == "done")
        {
            saw_done_2 = true;
        }
    }
    assert!(
        saw_done_2,
        "expected done LoadoutProgress on live-empty pending_targets"
    );
}

fn make_catalog(mods: Vec<Mod>) -> Catalog {
    Catalog {
        schema_version: 2,
        catalog_id: "test".into(),
        catalog_name: "Test".into(),
        updated_at: String::new(),
        min_app_version: None,
        games: vec![base_game()],
        mods,
    }
}

async fn start_counting_server(
    routes: Vec<(String, Vec<u8>)>,
) -> (TestServer, Arc<std::sync::Mutex<HashMap<String, usize>>>) {
    let map: Arc<HashMap<String, Vec<u8>>> = Arc::new(routes.into_iter().collect());
    let hits: Arc<std::sync::Mutex<HashMap<String, usize>>> =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
    let hits_bg = hits.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let map = map.clone();
            let hits_bg = hits_bg.clone();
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
                    .unwrap_or("/")
                    .to_string();
                {
                    let mut counts = hits_bg.lock().unwrap_or_else(|e| e.into_inner());
                    *counts.entry(path.clone()).or_insert(0) += 1;
                }
                if let Some(body) = map.get(&path) {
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
    (TestServer { addr, handle }, hits)
}

#[tokio::test]
async fn update_enabled_mod_installs_new_missing_dep_and_reenables_disabled_dep() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
    let c_v1 = make_zip(&[("BepInEx/plugins/c.dll", b"c-v1")]);

    let srv = start_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/b1.zip".into(), b_v1.clone()),
        ("/c1.zip".into(), c_v1.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        ),
        make_archive_mod(
            "c",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/c1.zip", srv.addr),
            &c_v1,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "c", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .disable_mod(GAME_ID, "c", false, CancellationToken::new())
        .await
        .unwrap();

    // Seed vanilla_snapshot to verify updating with new deps clears it.
    h.state_store
        .update(|st| {
            st.ensure_game(GAME_ID).vanilla_snapshot = vec!["c".into()];
            Ok(())
        })
        .await
        .unwrap();

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec!["b", "c"],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b1.zip", srv.addr),
            &b_v1,
            vec![],
        ),
        make_archive_mod(
            "c",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/c1.zip", srv.addr),
            &c_v1,
            vec![],
        ),
    ]);

    h.engine
        .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("update a with new missing+disabled deps");

    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert_eq!(gs.mods["a"].version, "2.0.0");
    assert!(gs.mods["a"].enabled);
    assert!(gs.mods["b"].enabled);
    assert!(gs.mods["c"].enabled);
    assert!(gs.vanilla_snapshot.is_empty());
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/a.dll")).unwrap(),
        b"a-v2"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/b.dll")).unwrap(),
        b"b-v1"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/c.dll")).unwrap(),
        b"c-v1"
    );
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn update_enabled_mod_conflict_in_new_dep_rolls_back_atomically() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
    let x_v1 = make_zip(&[("BepInEx/plugins/x.dll", b"x-v1")]);

    let srv = start_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/b1.zip".into(), b_v1.clone()),
        ("/x1.zip".into(), x_v1.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        ),
        make_archive_mod(
            "x",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/x1.zip", srv.addr),
            &x_v1,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "x", CancellationToken::new())
        .await
        .unwrap();

    let mut mod_b = make_archive_mod(
        "b",
        "1.0.0",
        Some("library"),
        vec![],
        format!("http://{}/b1.zip", srv.addr),
        &b_v1,
        vec![],
    );
    mod_b.conflicts = vec!["x".into()];
    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec!["b"],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        mod_b,
        make_archive_mod(
            "x",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/x1.zip", srv.addr),
            &x_v1,
            vec![],
        ),
    ]);

    let err = h
        .engine
        .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
        .await
        .expect_err("must reject conflicting new dep");
    assert!(matches!(err, AppError::ModConflict { .. }), "got {err:?}");

    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert_eq!(gs.mods["a"].version, "1.0.0");
    assert!(!gs.mods.contains_key("b"));
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/a.dll")).unwrap(),
        b"a-v1"
    );
    assert!(!h.game_path.join("BepInEx/plugins/b.dll").exists());
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn update_enabled_mod_v2_dropping_v1_conflict_does_not_false_conflict() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let x_v1 = make_zip(&[("BepInEx/plugins/x.dll", b"x-v1")]);

    let srv = start_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/x1.zip".into(), x_v1.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        ),
        make_archive_mod(
            "x",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/x1.zip", srv.addr),
            &x_v1,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "x", CancellationToken::new())
        .await
        .unwrap();

    // Simulate stale v1 metadata in state.json listing conflict with `x`.
    h.state_store
        .update(|st| {
            st.ensure_game(GAME_ID).mods.get_mut("a").unwrap().conflicts = vec!["x".into()];
            Ok(())
        })
        .await
        .unwrap();

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "x",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/x1.zip", srv.addr),
            &x_v1,
            vec![],
        ),
    ]);

    h.engine
        .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("v2 dropping v1 conflict must not false-conflict");
    let st = h.state_store.load().await.unwrap();
    assert_eq!(st.games[GAME_ID].mods["a"].version, "2.0.0");
    assert!(st.games[GAME_ID].mods["a"].conflicts.is_empty());
}

#[tokio::test]
async fn update_enabled_mod_file_handoff_to_new_dep_preserves_file_without_false_backup() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[
        ("BepInEx/plugins/a.dll", b"a-v1"),
        ("BepInEx/plugins/shared.dll", b"shared-v1"),
    ]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let b_v1 = make_zip(&[("BepInEx/plugins/shared.dll", b"shared-v2")]);

    let srv = start_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/b1.zip".into(), b_v1.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a1.zip", srv.addr),
        &a_v1,
        vec![],
    )]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec!["b"],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b1.zip", srv.addr),
            &b_v1,
            vec![],
        ),
    ]);

    h.engine
        .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("handoff update succeeds");

    let shared_path = h.game_path.join("BepInEx/plugins/shared.dll");
    assert_eq!(fs::read(&shared_path).unwrap(), b"shared-v2");
    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    let shared_key = normalize_path_key("BepInEx/plugins/shared.dll");
    assert!(
        !gs.backups.contains_key(&shared_key),
        "must not record A v1 file as vanilla backup"
    );
    assert!(gs.mods["b"].files.iter().all(|f| !f.backed_up));
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn update_disabled_mod_gains_dep_without_auto_enabling() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);

    let srv = start_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/b1.zip".into(), b_v1.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![make_archive_mod(
        "a",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/a1.zip", srv.addr),
        &a_v1,
        vec![],
    )]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .disable_mod(GAME_ID, "a", false, CancellationToken::new())
        .await
        .unwrap();

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec!["b"],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b1.zip", srv.addr),
            &b_v1,
            vec![],
        ),
    ]);

    h.engine
        .update_mod(&cat_v2, GAME_ID, "a", CancellationToken::new())
        .await
        .expect("disabled mod update succeeds");

    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert!(!gs.mods["a"].enabled);
    assert_eq!(gs.mods["a"].version, "2.0.0");
    assert_eq!(gs.mods["a"].requires, vec!["b"]);
    assert!(!gs.mods.contains_key("b"));

    let err = h
        .engine
        .enable_mod(Some(&cat_v2), GAME_ID, "a", false, CancellationToken::new())
        .await
        .expect_err("enabling disabled mod with missing dep must fail");
    assert!(
        matches!(err, AppError::MissingDeps { ref not_installed, .. } if not_installed == &vec!["b".to_string()]),
        "got {err:?}"
    );
}

#[tokio::test]
async fn update_all_updates_queued_dep_before_dependent_without_duplicate_download() {
    let h = setup_harness().await;
    let a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
    let b_v2 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v2")]);

    let (srv, hits) = start_counting_server(vec![
        ("/a1.zip".into(), a_v1.clone()),
        ("/a2.zip".into(), a_v2.clone()),
        ("/b1.zip".into(), b_v1.clone()),
        ("/b2.zip".into(), b_v2.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "a",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/a1.zip", srv.addr),
            &a_v1,
            vec![],
        ),
        make_archive_mod(
            "b",
            "1.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b1.zip", srv.addr),
            &b_v1,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "a", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "b", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .disable_mod(GAME_ID, "b", false, CancellationToken::new())
        .await
        .unwrap();

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "a",
            "2.0.0",
            Some("plugin"),
            vec!["b"],
            format!("http://{}/a2.zip", srv.addr),
            &a_v2,
            vec![],
        ),
        make_archive_mod(
            "b",
            "2.0.0",
            Some("library"),
            vec![],
            format!("http://{}/b2.zip", srv.addr),
            &b_v2,
            vec![],
        ),
    ]);

    let res = h
        .engine
        .update_all(&cat_v2, GAME_ID, CancellationToken::new())
        .await
        .expect("update_all succeeds");
    assert!(!res.cancelled);
    assert_eq!(res.updated, vec!["b", "a"]);
    assert!(res.failed.is_empty());

    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert!(gs.mods["b"].enabled);
    assert_eq!(gs.mods["b"].version, "2.0.0");
    assert!(gs.mods["a"].enabled);
    assert_eq!(gs.mods["a"].version, "2.0.0");
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/b.dll")).unwrap(),
        b"b-v2"
    );
    let b2_hits = hits.lock().unwrap().get("/b2.zip").copied().unwrap_or(0);
    assert_eq!(b2_hits, 1, "dep B v2 must only be downloaded once");
}

#[tokio::test]
async fn update_all_cancel_mid_batch_preserves_completed_and_stops() {
    let h = setup_harness().await;
    let m1_v1 = make_zip(&[("BepInEx/plugins/m1.dll", b"m1-v1")]);
    let m1_v2 = make_zip(&[("BepInEx/plugins/m1.dll", b"m1-v2")]);
    let m2_v1 = make_zip(&[("BepInEx/plugins/m2.dll", b"m2-v1")]);
    let m2_v2 = make_zip(&[("BepInEx/plugins/m2.dll", b"m2-v2")]);

    let srv = start_server(vec![
        ("/m1-1.zip".into(), m1_v1.clone()),
        ("/m1-2.zip".into(), m1_v2.clone()),
        ("/m2-1.zip".into(), m2_v1.clone()),
        ("/m2-2.zip".into(), m2_v2.clone()),
    ])
    .await;

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "m1",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/m1-1.zip", srv.addr),
            &m1_v1,
            vec![],
        ),
        make_archive_mod(
            "m2",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/m2-1.zip", srv.addr),
            &m2_v1,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat_v1, GAME_ID, "m1", CancellationToken::new())
        .await
        .unwrap();
    h.engine
        .install_mod(&cat_v1, GAME_ID, "m2", CancellationToken::new())
        .await
        .unwrap();

    let token = CancellationToken::new();
    let cancel_tok = token.clone();
    // Cancel deterministically as soon as the server receives the request for m2's v2 archive.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cancel_addr = listener.local_addr().expect("local addr");
    let m1_v2_srv = m1_v2.clone();
    let cancel_srv = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let m1_v2_srv = m1_v2_srv.clone();
            let cancel_tok = cancel_tok.clone();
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
                if path == "/m1-2.zip" {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        m1_v2_srv.len()
                    );
                    let _ = sock.write_all(header.as_bytes()).await;
                    let _ = sock.write_all(&m1_v2_srv).await;
                } else if path == "/m2-2.zip" {
                    cancel_tok.cancel();
                    // Hold open briefly until client drops after cancellation.
                    let _ = tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
        }
    });

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "m1",
            "2.0.0",
            Some("plugin"),
            vec![],
            format!("http://{cancel_addr}/m1-2.zip"),
            &m1_v2,
            vec![],
        ),
        make_archive_mod(
            "m2",
            "2.0.0",
            Some("plugin"),
            vec![],
            format!("http://{cancel_addr}/m2-2.zip"),
            &m2_v2,
            vec![],
        ),
    ]);

    let res = h
        .engine
        .update_all(&cat_v2, GAME_ID, token)
        .await
        .expect("cancelled update_all returns Ok with cancelled=true");
    cancel_srv.abort();

    assert!(res.cancelled);
    assert_eq!(res.updated, vec!["m1"]);
    assert!(res.failed.is_empty());

    let st = h.state_store.load().await.unwrap();
    let gs = &st.games[GAME_ID];
    assert_eq!(gs.mods["m1"].version, "2.0.0");
    assert_eq!(gs.mods["m2"].version, "1.0.0");
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/m1.dll")).unwrap(),
        b"m1-v2"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/m2.dll")).unwrap(),
        b"m2-v1"
    );
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn enable_and_restore_vanilla_fail_pre_mutation_when_preserved_config_missing() {
    let h = setup_harness().await;
    let zip = make_zip(&[
        ("BepInEx/plugins/alpha.dll", b"alpha-v1"),
        ("BepInEx/config/alpha.cfg", b"stock-cfg"),
    ]);
    let srv = start_server(vec![("/alpha.zip".into(), zip.clone())]).await;
    let cat = make_catalog(vec![make_archive_mod(
        "alpha",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/alpha.zip", srv.addr),
        &zip,
        vec!["BepInEx/config/*.cfg"],
    )]);

    h.engine
        .install_mod(&cat, GAME_ID, "alpha", CancellationToken::new())
        .await
        .unwrap();
    let cfg_path = h.game_path.join("BepInEx/config/alpha.cfg");
    fs::write(&cfg_path, b"user-edited").unwrap();

    h.engine
        .disable_all_mods(GAME_ID, CancellationToken::new())
        .await
        .unwrap();
    fs::remove_file(&cfg_path).unwrap();

    let err = h
        .engine
        .enable_mod(None, GAME_ID, "alpha", false, CancellationToken::new())
        .await
        .expect_err("enable must fail pre-mutation when preserved config missing");
    match err {
        AppError::NotFound { resource, message } => {
            assert_eq!(resource, "payload");
            assert!(
                message.contains("Repair"),
                "error should direct user to Repair, got: {message}"
            );
            assert!(
                message.contains("alpha.cfg"),
                "error should name missing preserved config, got: {message}"
            );
        }
        other => panic!("expected AppError::NotFound(payload), got {other:?}"),
    }

    // Verify zero disk/state mutation.
    assert!(!h.game_path.join("BepInEx/plugins/alpha.dll").exists());
    assert!(!cfg_path.exists());
    let st = h.state_store.load().await.unwrap();
    let alpha = &st.games[GAME_ID].mods["alpha"];
    assert!(!alpha.enabled);
    assert!(
        alpha
            .files
            .iter()
            .find(|f| f.rel_path == "BepInEx/config/alpha.cfg")
            .unwrap()
            .preserved_on_disable
    );
    assert_eq!(st.games[GAME_ID].vanilla_snapshot, vec!["alpha"]);
    assert_tmp_clean(&h.game_path);

    // restore_vanilla_snapshot also fails pre-mutation and preserves vanilla_snapshot.
    let err = h
        .engine
        .restore_vanilla_snapshot(None, GAME_ID, CancellationToken::new())
        .await
        .expect_err("restore_vanilla_snapshot must fail");
    match err {
        AppError::NotFound { resource, message } => {
            assert_eq!(resource, "payload");
            assert!(message.contains("Repair"), "got: {message}");
        }
        other => panic!("expected AppError::NotFound(payload), got {other:?}"),
    }
    let st_after = h.state_store.load().await.unwrap();
    assert_eq!(st_after.games[GAME_ID].vanilla_snapshot, vec!["alpha"]);
    assert!(!st_after.games[GAME_ID].mods["alpha"].enabled);
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn update_disabled_mod_clears_stale_preserved_on_disable_when_missing() {
    let h = setup_harness().await;
    let v1 = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p-v1"),
        ("BepInEx/config/deleted.cfg", b"v1-deleted"),
        ("BepInEx/config/intact.cfg", b"v1-intact"),
    ]);
    let v2 = make_zip(&[
        ("BepInEx/plugins/p.dll", b"p-v2"),
        ("BepInEx/config/deleted.cfg", b"v2-deleted"),
        ("BepInEx/config/intact.cfg", b"v2-intact"),
    ]);
    let srv = start_server(vec![
        ("/v1.zip".into(), v1.clone()),
        ("/v2.zip".into(), v2.clone()),
    ])
    .await;
    let cat_v1 = make_catalog(vec![make_archive_mod(
        "p",
        "1.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/v1.zip", srv.addr),
        &v1,
        vec!["BepInEx/config/*.cfg"],
    )]);
    let cat_v2 = make_catalog(vec![make_archive_mod(
        "p",
        "2.0.0",
        Some("plugin"),
        vec![],
        format!("http://{}/v2.zip", srv.addr),
        &v2,
        vec!["BepInEx/config/*.cfg"],
    )]);

    h.engine
        .install_mod(&cat_v1, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();
    let deleted_cfg = h.game_path.join("BepInEx/config/deleted.cfg");
    let intact_cfg = h.game_path.join("BepInEx/config/intact.cfg");
    fs::write(&deleted_cfg, b"user-deleted").unwrap();
    fs::write(&intact_cfg, b"user-intact").unwrap();

    h.engine
        .disable_mod(GAME_ID, "p", false, CancellationToken::new())
        .await
        .unwrap();
    fs::remove_file(&deleted_cfg).unwrap();

    h.engine
        .update_mod(&cat_v2, GAME_ID, "p", CancellationToken::new())
        .await
        .unwrap();

    let st = h.state_store.load().await.unwrap();
    let p = &st.games[GAME_ID].mods["p"];
    assert!(!p.enabled);
    assert_eq!(p.version, "2.0.0");
    assert!(
        !p.files
            .iter()
            .find(|f| f.rel_path == "BepInEx/config/deleted.cfg")
            .unwrap()
            .preserved_on_disable
    );
    assert!(
        p.files
            .iter()
            .find(|f| f.rel_path == "BepInEx/config/intact.cfg")
            .unwrap()
            .preserved_on_disable
    );

    let gs = h.engine.reconcile_game(GAME_ID).await.unwrap();
    assert_eq!(gs.mods["p"].status, ModStatus::Ok);

    h.engine
        .enable_mod(None, GAME_ID, "p", false, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/p.dll")).unwrap(),
        b"p-v2"
    );
    assert_eq!(fs::read(&deleted_cfg).unwrap(), b"v2-deleted");
    assert_eq!(fs::read(&intact_cfg).unwrap(), b"user-intact");
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn uninstall_disabled_mod_with_missing_preserved_config_succeeds() {
    for remove_modified_configs in [false, true] {
        let h = setup_harness().await;
        let zip = make_zip(&[
            ("BepInEx/plugins/p.dll", b"p-v1"),
            ("BepInEx/config/p.cfg", b"stock-cfg"),
        ]);
        let srv = start_server(vec![("/p.zip".into(), zip.clone())]).await;
        let cat = make_catalog(vec![make_archive_mod(
            "p",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/p.zip", srv.addr),
            &zip,
            vec!["BepInEx/config/*.cfg"],
        )]);

        h.engine
            .install_mod(&cat, GAME_ID, "p", CancellationToken::new())
            .await
            .unwrap();
        let cfg_path = h.game_path.join("BepInEx/config/p.cfg");
        fs::write(&cfg_path, b"user-cfg").unwrap();
        h.engine
            .disable_mod(GAME_ID, "p", false, CancellationToken::new())
            .await
            .unwrap();
        fs::remove_file(&cfg_path).unwrap();

        h.engine
            .uninstall_mod(
                GAME_ID,
                "p",
                false,
                remove_modified_configs,
                CancellationToken::new(),
            )
            .await
            .expect("uninstall disabled mod with missing preserved config must succeed");

        let st = h.state_store.load().await.unwrap();
        assert!(!st.games[GAME_ID].mods.contains_key("p"));
        assert!(!disabled_mod_dir(&h.game_path, "p").exists());
        assert_tmp_clean(&h.game_path);
    }
}

#[tokio::test]
async fn stage_mod_for_enable_redownloads_disabled_dep_with_missing_preserved_config() {
    let h = setup_harness().await;
    let dep_zip = make_zip(&[
        ("BepInEx/plugins/dep.dll", b"dep-v1"),
        ("BepInEx/config/deleted.cfg", b"stock-deleted"),
        ("BepInEx/config/intact.cfg", b"stock-intact"),
    ]);
    let child_zip = make_zip(&[("BepInEx/plugins/child.dll", b"child-v1")]);
    let srv = start_server(vec![
        ("/dep.zip".into(), dep_zip.clone()),
        ("/child.zip".into(), child_zip.clone()),
    ])
    .await;
    let cat = make_catalog(vec![
        make_archive_mod(
            "dep",
            "1.0.0",
            Some("plugin"),
            vec![],
            format!("http://{}/dep.zip", srv.addr),
            &dep_zip,
            vec!["BepInEx/config/*.cfg"],
        ),
        make_archive_mod(
            "child",
            "1.0.0",
            Some("plugin"),
            vec!["dep"],
            format!("http://{}/child.zip", srv.addr),
            &child_zip,
            vec![],
        ),
    ]);

    h.engine
        .install_mod(&cat, GAME_ID, "dep", CancellationToken::new())
        .await
        .unwrap();
    let deleted_cfg = h.game_path.join("BepInEx/config/deleted.cfg");
    let intact_cfg = h.game_path.join("BepInEx/config/intact.cfg");
    fs::write(&deleted_cfg, b"user-deleted").unwrap();
    fs::write(&intact_cfg, b"user-intact").unwrap();

    h.engine
        .disable_mod(GAME_ID, "dep", false, CancellationToken::new())
        .await
        .unwrap();
    fs::remove_file(&deleted_cfg).unwrap();

    // Installing child requires dep; stage_mod_for_enable sees missing preserved config and falls back to re-download.
    h.engine
        .install_mod(&cat, GAME_ID, "child", CancellationToken::new())
        .await
        .expect("install child must recover disabled dep via re-download fallback");

    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/dep.dll")).unwrap(),
        b"dep-v1"
    );
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/child.dll")).unwrap(),
        b"child-v1"
    );
    assert_eq!(fs::read(&deleted_cfg).unwrap(), b"stock-deleted");
    assert_eq!(
        fs::read(&intact_cfg).unwrap(),
        b"user-intact",
        "re-download fallback must preserve intact sibling preserved config"
    );
    assert!(
        !disabled_mod_dir(&h.game_path, "dep").exists(),
        "stale disabled payload dir should be cleaned after re-download enable"
    );
    let st = h.state_store.load().await.unwrap();
    assert!(st.games[GAME_ID].mods["dep"].enabled);
    assert!(
        st.games[GAME_ID].mods["dep"]
            .files
            .iter()
            .all(|f| !f.preserved_on_disable)
    );
    assert!(st.games[GAME_ID].backups.is_empty());
    assert_tmp_clean(&h.game_path);
}

#[tokio::test]
async fn game_running_blocks_all_ten_mutating_ops_before_writes_or_downloads() {
    use crate::{
        loadout::{LoadoutCode, plan_loadout},
        platform::RunningProcess,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    let h = setup_harness().await;
    let mod_a_v1 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let mod_a_v2 = make_zip(&[("BepInEx/plugins/a.dll", b"a-v2")]);
    let mod_b_v1 = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);

    let server = start_server(vec![
        ("/a-v1.zip".into(), mod_a_v1.clone()),
        ("/b-v1.zip".into(), mod_b_v1.clone()),
    ])
    .await;
    let base = format!("http://{}", server.addr);

    let cat_v1 = make_catalog(vec![
        make_archive_mod(
            "mod-a",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("{base}/a-v1.zip"),
            &mod_a_v1,
            vec![],
        ),
        make_archive_mod(
            "mod-b",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("{base}/b-v1.zip"),
            &mod_b_v1,
            vec![],
        ),
    ]);

    // Install mod-a (enabled) and mod-b (installed, then disabled) while game is NOT running.
    h.engine
        .install_mod(&cat_v1, GAME_ID, "mod-a", CancellationToken::new())
        .await
        .expect("install mod-a");
    h.engine
        .install_mod(&cat_v1, GAME_ID, "mod-b", CancellationToken::new())
        .await
        .expect("install mod-b");
    h.engine
        .disable_mod(GAME_ID, "mod-b", false, CancellationToken::new())
        .await
        .expect("disable mod-b");
    // Seed a vanilla snapshot containing mod-b so restore_vanilla_snapshot has work to do.
    h.state_store
        .update(|st| {
            st.ensure_game(GAME_ID).vanilla_snapshot = vec!["mod-b".into()];
            Ok(())
        })
        .await
        .expect("seed snapshot");
    // Corrupt mod-a on disk so repair_mod would otherwise re-download it.
    fs::write(h.game_path.join("BepInEx/plugins/a.dll"), b"corrupt").expect("corrupt a.dll");

    // Start a counting HTTP server that records any download attempt.
    let hits = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let count_addr = listener.local_addr().expect("addr");
    let hits_srv = hits.clone();
    let count_handle = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            hits_srv.fetch_add(1, Ordering::SeqCst);
            let _ = sock
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let count_base = format!("http://{count_addr}");

    let cat_v2 = make_catalog(vec![
        make_archive_mod(
            "mod-a",
            "2.0.0",
            Some("mod"),
            vec![],
            format!("{count_base}/a-v2.zip"),
            &mod_a_v2,
            vec![],
        ),
        make_archive_mod(
            "mod-b",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("{count_base}/b-v1.zip"),
            &mod_b_v1,
            vec![],
        ),
        make_archive_mod(
            "mod-c",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("{count_base}/c-v1.zip"),
            &mod_b_v1,
            vec![],
        ),
    ]);

    let running_engine = h.engine.clone().with_running_process_probe(|_, _| {
        Ok(Some(RunningProcess {
            executable: GAME_EXE.to_string(),
            pid: 9999,
        }))
    });

    let assert_game_running = |label: &str, err: AppError| {
        assert!(
            matches!(
                err,
                AppError::GameRunning {
                    ref game_id,
                    ref executable,
                    pid: 9999,
                } if game_id == GAME_ID && executable == GAME_EXE
            ),
            "{label} expected GameRunning, got {err:?}"
        );
    };

    // 1. install_mod
    assert_game_running(
        "install_mod",
        running_engine
            .install_mod(&cat_v2, GAME_ID, "mod-c", CancellationToken::new())
            .await
            .expect_err("install_mod must block"),
    );
    // 2. update_mod
    assert_game_running(
        "update_mod",
        running_engine
            .update_mod(&cat_v2, GAME_ID, "mod-a", CancellationToken::new())
            .await
            .expect_err("update_mod must block"),
    );
    // 3. update_all
    assert_game_running(
        "update_all",
        running_engine
            .update_all(&cat_v2, GAME_ID, CancellationToken::new())
            .await
            .expect_err("update_all must block"),
    );
    // 4. enable_mod
    assert_game_running(
        "enable_mod",
        running_engine
            .enable_mod(
                Some(&cat_v2),
                GAME_ID,
                "mod-b",
                false,
                CancellationToken::new(),
            )
            .await
            .expect_err("enable_mod must block"),
    );
    // 5. disable_mod
    assert_game_running(
        "disable_mod",
        running_engine
            .disable_mod(GAME_ID, "mod-a", false, CancellationToken::new())
            .await
            .expect_err("disable_mod must block"),
    );
    // 6. disable_all_mods
    assert_game_running(
        "disable_all_mods",
        running_engine
            .disable_all_mods(GAME_ID, CancellationToken::new())
            .await
            .expect_err("disable_all_mods must block"),
    );
    // 7. uninstall_mod
    assert_game_running(
        "uninstall_mod",
        running_engine
            .uninstall_mod(GAME_ID, "mod-a", false, false, CancellationToken::new())
            .await
            .expect_err("uninstall_mod must block"),
    );
    // 8. repair_mod
    assert_game_running(
        "repair_mod",
        running_engine
            .repair_mod(Some(&cat_v2), GAME_ID, "mod-a", CancellationToken::new())
            .await
            .expect_err("repair_mod must block"),
    );
    // 9. restore_vanilla_snapshot
    assert_game_running(
        "restore_vanilla_snapshot",
        running_engine
            .restore_vanilla_snapshot(Some(&cat_v2), GAME_ID, CancellationToken::new())
            .await
            .expect_err("restore_vanilla_snapshot must block"),
    );
    // 10. apply_loadout
    let cur_state = h.state_store.load().await.expect("load state");
    let plan = plan_loadout(
        &LoadoutCode {
            game_id: GAME_ID.into(),
            mod_ids: vec!["mod-b".into()],
        },
        &cat_v2,
        &cur_state,
        false,
    );
    assert!(plan.can_apply(), "plan must be applicable");
    assert_game_running(
        "apply_loadout",
        running_engine
            .apply_loadout(&cat_v2, &plan, CancellationToken::new())
            .await
            .expect_err("apply_loadout must block"),
    );

    count_handle.abort();
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no HTTP download attempts may run when game is running"
    );
    assert_tmp_clean(&h.game_path);
    assert_eq!(
        fs::read(h.game_path.join("BepInEx/plugins/a.dll")).unwrap(),
        b"corrupt",
        "on-disk file must remain untouched"
    );
    let after = h.state_store.load().await.expect("load state after");
    assert!(after.games[GAME_ID].mods["mod-a"].enabled);
    assert!(!after.games[GAME_ID].mods["mod-b"].enabled);
    assert_eq!(
        after.games[GAME_ID].vanilla_snapshot,
        vec!["mod-b".to_string()],
        "vanilla_snapshot must not be cleared on GameRunning rejection"
    );
}

#[tokio::test]
async fn game_running_does_not_block_reconcile_or_verify_integrity() {
    use crate::platform::RunningProcess;

    let h = setup_harness().await;
    let mod_a = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let server = start_server(vec![("/a.zip".into(), mod_a.clone())]).await;
    let cat = make_catalog(vec![make_archive_mod(
        "mod-a",
        "1.0.0",
        Some("mod"),
        vec![],
        format!("http://{}/a.zip", server.addr),
        &mod_a,
        vec![],
    )]);
    h.engine
        .install_mod(&cat, GAME_ID, "mod-a", CancellationToken::new())
        .await
        .expect("install");

    let running_engine = h.engine.clone().with_running_process_probe(|_, _| {
        Ok(Some(RunningProcess {
            executable: GAME_EXE.to_string(),
            pid: 4242,
        }))
    });

    let gs = running_engine
        .reconcile_game(GAME_ID)
        .await
        .expect("reconcile_game must not block while running");
    assert!(gs.mods["mod-a"].enabled);

    let verify = running_engine
        .verify_mod_integrity(GAME_ID, "mod-a", CancellationToken::new())
        .await
        .expect("verify_mod_integrity must not block while running");
    assert!(verify.ok);
}

#[tokio::test]
async fn missing_folder_disable_and_uninstall_still_clean_orphans_with_running_probe() {
    use crate::platform::RunningProcess;

    let h = setup_harness().await;
    let mod_a = make_zip(&[("BepInEx/plugins/a.dll", b"a-v1")]);
    let mod_b = make_zip(&[("BepInEx/plugins/b.dll", b"b-v1")]);
    let server = start_server(vec![
        ("/a.zip".into(), mod_a.clone()),
        ("/b.zip".into(), mod_b.clone()),
    ])
    .await;
    let cat = make_catalog(vec![
        make_archive_mod(
            "mod-a",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("http://{}/a.zip", server.addr),
            &mod_a,
            vec![],
        ),
        make_archive_mod(
            "mod-b",
            "1.0.0",
            Some("mod"),
            vec![],
            format!("http://{}/b.zip", server.addr),
            &mod_b,
            vec![],
        ),
    ]);
    h.engine
        .install_mod(&cat, GAME_ID, "mod-a", CancellationToken::new())
        .await
        .expect("install a");
    h.engine
        .install_mod(&cat, GAME_ID, "mod-b", CancellationToken::new())
        .await
        .expect("install b");

    // Delete the deployed game folder from disk.
    fs::remove_dir_all(&h.game_path).expect("delete game dir");

    let running_engine = h.engine.clone().with_running_process_probe(|_, _| {
        Ok(Some(RunningProcess {
            executable: GAME_EXE.to_string(),
            pid: 5555,
        }))
    });

    let disabled = running_engine
        .disable_mod(GAME_ID, "mod-a", false, CancellationToken::new())
        .await
        .expect("missing-folder disable_mod must clean orphans");
    assert_eq!(disabled, vec!["mod-a".to_string()]);

    let uninstalled = running_engine
        .uninstall_mod(GAME_ID, "mod-b", false, false, CancellationToken::new())
        .await
        .expect("missing-folder uninstall_mod must clean orphans");
    assert_eq!(uninstalled, vec!["mod-b".to_string()]);
}

#[tokio::test]
async fn ensure_game_not_running_returns_cancelled_when_token_pre_cancelled() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let h = setup_harness().await;
    let probed = Arc::new(AtomicBool::new(false));
    let probed_flag = Arc::clone(&probed);
    let engine = h.engine.clone().with_running_process_probe(move |_, _| {
        probed_flag.store(true, Ordering::SeqCst);
        Ok(None)
    });

    let token = CancellationToken::new();
    token.cancel();
    let err = engine
        .ensure_game_not_running(&h.game_path, GAME_ID, &token)
        .await
        .expect_err("pre-cancelled token must return Cancelled");
    assert!(matches!(err, AppError::Cancelled), "got {err:?}");
    assert!(
        !probed.load(Ordering::SeqCst),
        "probe must not run when token is already cancelled"
    );
}
