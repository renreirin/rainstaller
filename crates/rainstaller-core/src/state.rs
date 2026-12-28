use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Mutex;

use crate::{
    config::write_file_atomic,
    error::{AppError, Result, map_io_error},
};

pub const STATE_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub games: BTreeMap<String, GameState>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            games: BTreeMap::new(),
        }
    }
}

impl State {
    pub fn ensure_game(&mut self, game_id: &str) -> &mut GameState {
        self.games.entry(game_id.to_string()).or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployed_root: Option<PathBuf>,
    #[serde(default)]
    pub mods: BTreeMap<String, InstalledMod>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub backups: BTreeMap<String, BackupEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vanilla_snapshot: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModStatus {
    #[serde(rename = "ok")]
    #[default]
    Ok,
    #[serde(rename = "drifted")]
    Drifted,
    #[serde(rename = "missing-payload")]
    MissingPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledMod {
    pub id: String,
    pub game_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    pub enabled: bool,
    #[serde(default)]
    pub status: ModStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub installed_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub updated_at: String,
    #[serde(default)]
    pub files: Vec<DeployedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployedFile {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
    pub backed_up: bool,
    pub preserve: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preserved_on_disable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub rel_path: String,
    pub backup_file: String,
    pub sha256: String,
    pub size: u64,
}

pub fn normalize_path_key(rel_path: &str) -> String {
    rel_path.trim().replace('\\', "/").to_lowercase()
}

pub fn backup_filename(rel_path: &str) -> String {
    let digest = Sha256::digest(normalize_path_key(rel_path).as_bytes());
    format!("{}.bak", hex::encode(digest))
}

pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn normalize_state(state: &mut State) -> Result<()> {
    if state.schema_version == 0 {
        state.schema_version = STATE_SCHEMA_VERSION;
    } else if state.schema_version != STATE_SCHEMA_VERSION {
        return Err(AppError::SchemaUnsupported {
            found: state.schema_version,
            supported: STATE_SCHEMA_VERSION,
            message: format!(
                "unsupported state schema version {}; supported version is {}",
                state.schema_version, STATE_SCHEMA_VERSION
            ),
        });
    }
    Ok(())
}

fn backup_state_v1_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "state.json".into());
    name.push(".v1.bak");
    path.with_file_name(name)
}

fn backup_v1_state_sync(path: &Path, backup_path: &Path) -> Result<()> {
    match fs::remove_file(backup_path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(map_io_error(err, backup_path)),
    }
    fs::rename(path, backup_path).map_err(|err| map_io_error(err, path))
}

fn load_state_sync(path: &Path) -> Result<State> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
        Err(err) => return Err(map_io_error(err, path)),
    };

    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| AppError::InvalidInput(format!("parse state {}: {err}", path.display())))?;

    if let Some(version) = val.get("schemaVersion").and_then(|v| v.as_u64()) {
        if version == 1 {
            let backup_path = backup_state_v1_path(path);
            backup_v1_state_sync(path, &backup_path)?;
            let mut fresh = State::default();
            save_state_sync(path, &mut fresh)?;
            return Ok(fresh);
        }
        if version != 0 && version != u64::from(STATE_SCHEMA_VERSION) {
            return Err(AppError::SchemaUnsupported {
                found: version.min(u64::from(u32::MAX)) as u32,
                supported: STATE_SCHEMA_VERSION,
                message: format!(
                    "unsupported state schema version {version}; supported version is {STATE_SCHEMA_VERSION}"
                ),
            });
        }
    }

    let mut state: State = serde_json::from_value(val)
        .map_err(|err| AppError::InvalidInput(format!("parse state {}: {err}", path.display())))?;
    normalize_state(&mut state)?;
    Ok(state)
}

fn save_state_sync(path: &Path, state: &mut State) -> Result<()> {
    normalize_state(state)?;
    let mut encoded = serde_json::to_vec_pretty(state)
        .map_err(|err| AppError::InvalidInput(format!("encode state: {err}")))?;
    encoded.push(b'\n');
    write_file_atomic(path, &encoded)
}

#[derive(Clone)]
pub struct StateStore {
    path: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl StateStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn load(&self) -> Result<State> {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            load_state_sync(&path)
        })
        .await?
    }

    pub async fn save(&self, state: &State) -> Result<()> {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.path.clone();
        let mut state = state.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            save_state_sync(&path, &mut state)
        })
        .await?
    }

    pub async fn update<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut State) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        let guard = self.lock.clone().lock_owned().await;
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let mut state = load_state_sync(&path)?;
            let out = f(&mut state)?;
            save_state_sync(&path, &mut state)?;
            Ok(out)
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use std::fs;
    use tempfile::TempDir;

    fn sample_mod(game_id: &str, mod_id: &str) -> InstalledMod {
        InstalledMod {
            id: mod_id.into(),
            game_id: game_id.into(),
            name: format!("Mod {mod_id}"),
            version: "1.2.3".into(),
            role: "plugin".into(),
            enabled: true,
            status: ModStatus::MissingPayload,
            requires: vec!["base".into()],
            conflicts: vec![],
            installed_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
            files: vec![DeployedFile {
                rel_path: "BepInEx/plugins/mod.dll".into(),
                sha256: "deadbeef".into(),
                size: 42,
                backed_up: true,
                preserve: false,
                preserved_on_disable: true,
            }],
        }
    }

    #[tokio::test]
    async fn load_missing_returns_default_v2() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));
        let state = store.load().await.expect("load missing");
        assert_eq!(state.schema_version, STATE_SCHEMA_VERSION);
        assert!(state.games.is_empty());
        assert!(!store.path().exists());
    }

    #[tokio::test]
    async fn save_and_load_round_trip_uses_camelcase_json() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));

        let mut state = State::default();
        let game = state.ensure_game("ror2");
        game.deployed_root = Some(PathBuf::from("C:/Games/RoR2"));
        game.mods
            .insert("mod-a".into(), sample_mod("ror2", "mod-a"));
        game.backups.insert(
            normalize_path_key("winhttp.dll"),
            BackupEntry {
                rel_path: "winhttp.dll".into(),
                backup_file: backup_filename("winhttp.dll"),
                sha256: "abcd".into(),
                size: 100,
            },
        );

        store.save(&state).await.expect("save state");
        let raw = fs::read_to_string(store.path()).expect("read state.json");
        assert!(raw.ends_with('\n'));
        let val: serde_json::Value = serde_json::from_str(&raw).expect("parse json");
        assert_eq!(val["schemaVersion"], 2);
        assert_eq!(val["games"]["ror2"]["deployedRoot"], "C:/Games/RoR2");
        assert_eq!(val["games"]["ror2"]["mods"]["mod-a"]["gameId"], "ror2");
        assert_eq!(
            val["games"]["ror2"]["mods"]["mod-a"]["status"],
            "missing-payload"
        );
        assert_eq!(
            val["games"]["ror2"]["mods"]["mod-a"]["installedAt"],
            "2026-01-01T00:00:00Z"
        );
        assert_eq!(
            val["games"]["ror2"]["mods"]["mod-a"]["files"][0]["relPath"],
            "BepInEx/plugins/mod.dll"
        );
        assert_eq!(
            val["games"]["ror2"]["mods"]["mod-a"]["files"][0]["backedUp"],
            true
        );
        assert_eq!(
            val["games"]["ror2"]["mods"]["mod-a"]["files"][0]["preservedOnDisable"],
            true
        );

        let loaded = store.load().await.expect("reload state");
        assert_eq!(loaded, state);
    }

    #[tokio::test]
    async fn update_rolls_back_when_closure_errors() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));

        store
            .update(|s| {
                s.ensure_game("ror2")
                    .mods
                    .insert("m1".into(), sample_mod("ror2", "m1"));
                Ok(())
            })
            .await
            .expect("initial update");

        let before = fs::read_to_string(store.path()).expect("read before");
        let err = store
            .update(|s| {
                s.ensure_game("ror2").mods.clear();
                Err::<(), _>(AppError::Busy("abort".into()))
            })
            .await
            .expect_err("closure error must propagate");
        assert_eq!(err.code(), "ERR_BUSY");
        assert_eq!(
            fs::read_to_string(store.path()).expect("read after"),
            before
        );
    }

    #[tokio::test]
    async fn concurrent_updates_preserve_all_games() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));

        let mut handles = Vec::new();
        for i in 0..16 {
            let store = store.clone();
            handles.push(tokio::spawn(async move {
                let game_id = format!("game-{i}");
                store
                    .update(move |s| {
                        s.ensure_game(&game_id)
                            .mods
                            .insert("m".into(), sample_mod(&game_id, "m"));
                        Ok(())
                    })
                    .await
            }));
        }
        for handle in handles {
            handle.await.expect("join").expect("update ok");
        }

        let state = store.load().await.expect("load final");
        assert_eq!(state.games.len(), 16);
        for i in 0..16 {
            assert!(state.games.contains_key(&format!("game-{i}")));
        }
    }

    #[tokio::test]
    async fn corrupt_json_errors_without_modifying_file() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));
        let corrupt = "{not json";
        fs::write(store.path(), corrupt).expect("write corrupt");

        let err = store.load().await.expect_err("corrupt must fail");
        assert_eq!(err.code(), "ERR_VALIDATION");
        assert_eq!(
            fs::read_to_string(store.path()).expect("read back"),
            corrupt
        );
    }

    #[tokio::test]
    async fn schema_v0_normalizes_to_v2() {
        let dir = TempDir::new().expect("temp dir");
        let store = StateStore::new(dir.path().join("state.json"));
        fs::write(store.path(), r#"{"schemaVersion": 0, "games": {}}"#).expect("write v0");

        let state = store.load().await.expect("v0 normalizes");
        assert_eq!(state.schema_version, STATE_SCHEMA_VERSION);
        assert!(state.games.is_empty());
    }

    #[tokio::test]
    async fn schema_v1_backs_up_and_initializes_fresh_v2() {
        let dir = TempDir::new().expect("temp dir");
        let state_path = dir.path().join("state.json");
        let backup_path = dir.path().join("state.json.v1.bak");
        let store = StateStore::new(state_path.clone());

        let legacy_v1 = r#"{
  "schemaVersion": 1,
  "games": {
    "gtfo": {
      "vaulted": true,
      "mods": {
        "bepinex": {
          "id": "bepinex",
          "gameId": "gtfo",
          "version": "5.4.21",
          "enabled": true,
          "status": "missing-vault"
        }
      }
    }
  }
}"#;
        fs::write(&state_path, legacy_v1).expect("write v1");

        let loaded = store.load().await.expect("v1 should migrate cleanly");
        assert_eq!(loaded.schema_version, STATE_SCHEMA_VERSION);
        assert!(loaded.games.is_empty());

        assert!(backup_path.exists());
        assert_eq!(
            fs::read_to_string(&backup_path).expect("read bak"),
            legacy_v1
        );

        let disk_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).expect("read fresh v2"))
                .expect("parse fresh v2");
        assert_eq!(disk_val["schemaVersion"], STATE_SCHEMA_VERSION);

        store
            .update(|s| {
                s.ensure_game("gtfo").deployed_root = Some(PathBuf::from("C:/Games/GTFO"));
                Ok(())
            })
            .await
            .expect("update after v1 migration succeeds");

        // Second v1 encounter replaces existing .v1.bak cleanly on Windows.
        let legacy_v1_second = r#"{"schemaVersion": 1, "games": {"repo": {}}}"#;
        fs::write(&state_path, legacy_v1_second).expect("write second v1");
        let reloaded = store.load().await.expect("second v1 migrates cleanly");
        assert_eq!(reloaded.schema_version, STATE_SCHEMA_VERSION);
        assert!(reloaded.games.is_empty());
        assert_eq!(
            fs::read_to_string(&backup_path).expect("read replaced bak"),
            legacy_v1_second
        );
    }

    #[tokio::test]
    async fn schema_v3_rejected_as_unsupported() {
        let dir = TempDir::new().expect("temp dir");
        let state_path = dir.path().join("state.json");
        let backup_path = dir.path().join("state.json.v1.bak");
        let store = StateStore::new(state_path.clone());
        let raw_v3 = r#"{"schemaVersion": 3, "games": {}}"#;
        fs::write(&state_path, raw_v3).expect("write v3");

        let err = store.load().await.expect_err("unsupported v3 must fail");
        assert!(
            matches!(
                err,
                AppError::SchemaUnsupported {
                    found: 3,
                    supported: STATE_SCHEMA_VERSION,
                    ..
                }
            ),
            "version 3 got {err:?}"
        );
        assert!(!backup_path.exists());
        assert_eq!(
            fs::read_to_string(&state_path).expect("read back v3"),
            raw_v3
        );
    }

    #[test]
    fn helpers_normalize_hash_and_format_rfc3339() {
        assert_eq!(
            normalize_path_key(r"  BepInEx\Plugins\Foo.DLL  "),
            "bepinex/plugins/foo.dll"
        );
        let b1 = backup_filename(r"BepInEx\Plugins\Foo.DLL");
        let b2 = backup_filename("bepinex/plugins/foo.dll");
        assert_eq!(b1, b2);
        assert!(b1.ends_with(".bak"));
        assert_eq!(b1.len(), 64 + 4);
        assert!(
            b1[..64]
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );

        let ts = now_rfc3339();
        time::OffsetDateTime::parse(&ts, &time::format_description::well_known::Rfc3339)
            .expect("valid rfc3339");
    }

    #[test]
    fn installed_mod_deserializes_v0_1_1_without_conflicts() {
        let raw = r#"{
            "id": "legacy-mod",
            "gameId": "gtfo",
            "name": "Legacy",
            "version": "1.0.0",
            "role": "plugin",
            "enabled": true,
            "status": "ok",
            "requires": ["gtfo-bepinexpack"],
            "files": []
        }"#;
        let parsed: InstalledMod = serde_json::from_str(raw).expect("v0.1.1 InstalledMod parses");
        assert!(parsed.conflicts.is_empty());
        assert_eq!(parsed.requires, vec!["gtfo-bepinexpack"]);
    }

    #[test]
    fn state_json_deserializes_without_vanilla_snapshot_and_omits_when_empty() {
        let raw = r#"{
            "schemaVersion": 2,
            "games": {
                "ror2": {
                    "deployedRoot": "C:/Games/RoR2",
                    "mods": {}
                }
            }
        }"#;
        let parsed: State = serde_json::from_str(raw).expect("pre-v0.1.4 state parses");
        assert!(parsed.games["ror2"].vanilla_snapshot.is_empty());

        let encoded = serde_json::to_value(&parsed).expect("encode state");
        assert!(
            encoded["games"]["ror2"].get("vanillaSnapshot").is_none(),
            "empty vanillaSnapshot must be omitted: {encoded}"
        );

        let mut with_snap = parsed;
        with_snap.ensure_game("ror2").vanilla_snapshot = vec!["fw".into(), "plugin".into()];
        let encoded_with = serde_json::to_value(&with_snap).expect("encode with snapshot");
        assert_eq!(
            encoded_with["games"]["ror2"]["vanillaSnapshot"],
            serde_json::json!(["fw", "plugin"])
        );
    }
}
