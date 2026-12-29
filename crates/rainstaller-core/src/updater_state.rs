//! Machine-managed persistent cache store for the self-updater lifecycle.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::{
    config::write_file_atomic,
    error::{AppError, Result},
    updater::UpdateInfo,
};

const STATE_FILENAME: &str = "state.json";
const INVALID_PENDING_EXE_NAME: &str = ".invalid-pending-exe";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdate {
    pub version: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub exe_filename: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub release_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedUpdate {
    pub version: String,
    pub notes: String,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterCacheState {
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub cached_release: Option<UpdateInfo>,
    #[serde(default)]
    pub last_check_unix: Option<i64>,
    #[serde(default)]
    pub last_check_ok: bool,
    #[serde(default)]
    pub announced_version: Option<String>,
    #[serde(default)]
    pub pending: Option<PendingUpdate>,
    #[serde(default)]
    pub applied: Option<AppliedUpdate>,
}

#[derive(Clone)]
pub struct UpdaterStore {
    updates_dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

fn is_safe_filename(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed != name || trimmed.contains(['/', '\\', ':', '\0']) {
        return false;
    }
    let mut components = Path::new(trimmed).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn is_cleanup_candidate(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".part") || (lower.starts_with("rainstaller-") && lower.ends_with(".exe"))
}

impl UpdaterStore {
    pub fn new(updates_dir: PathBuf) -> Self {
        Self {
            updates_dir,
            lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn updates_dir(&self) -> &Path {
        &self.updates_dir
    }

    pub fn state_path(&self) -> PathBuf {
        self.updates_dir.join(STATE_FILENAME)
    }

    pub fn pending_exe_path(&self, pending: &PendingUpdate) -> PathBuf {
        if is_safe_filename(&pending.exe_filename) {
            self.updates_dir.join(&pending.exe_filename)
        } else {
            self.updates_dir.join(INVALID_PENDING_EXE_NAME)
        }
    }

    pub fn load(&self) -> UpdaterCacheState {
        let Ok(raw) = fs::read_to_string(self.state_path()) else {
            return UpdaterCacheState::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, state: &UpdaterCacheState) -> Result<()> {
        let mut encoded = serde_json::to_vec_pretty(state)
            .map_err(|err| AppError::InvalidInput(format!("encode updater state: {err}")))?;
        encoded.push(b'\n');
        write_file_atomic(&self.state_path(), &encoded)
    }

    pub fn cleanup_old_cached_exes(&self, keep_filename: Option<&str>) {
        let Ok(entries) = fs::read_dir(&self.updates_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if name.eq_ignore_ascii_case(STATE_FILENAME) {
                continue;
            }
            if keep_filename.is_some_and(|keep| name.eq_ignore_ascii_case(keep)) {
                continue;
            }
            if is_cleanup_candidate(name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    pub async fn load_async(&self) -> UpdaterCacheState {
        let guard = self.lock.clone().lock_owned().await;
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            store.load()
        })
        .await
        .unwrap_or_default()
    }

    pub async fn save_async(&self, state: &UpdaterCacheState) -> Result<()> {
        let guard = self.lock.clone().lock_owned().await;
        let store = self.clone();
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            store.save(&state)
        })
        .await?
    }

    pub async fn update_async<F, R>(&self, mutate: F) -> Result<R>
    where
        F: FnOnce(&mut UpdaterCacheState) -> R + Send + 'static,
        R: Send + 'static,
    {
        let guard = self.lock.clone().lock_owned().await;
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let mut state = store.load();
            let before = state.clone();
            let result = mutate(&mut state);
            if state != before {
                store.save(&state)?;
            }
            Ok(result)
        })
        .await?
    }

    pub async fn cleanup_old_cached_exes_async(&self, keep_filename: Option<&str>) {
        let guard = self.lock.clone().lock_owned().await;
        let store = self.clone();
        let keep = keep_filename.map(str::to_string);
        let _ = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            store.cleanup_old_cached_exes(keep.as_deref());
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[tokio::test]
    async fn updater_store_round_trips_state_and_recovers_from_corrupt_json() {
        let dir = TempDir::new().expect("temp dir");
        let store = UpdaterStore::new(dir.path().join("updates"));

        // Missing file recovers cleanly to default.
        assert_eq!(store.load(), UpdaterCacheState::default());
        assert_eq!(store.load_async().await, UpdaterCacheState::default());

        let state = UpdaterCacheState {
            etag: Some("\"etag-123\"".into()),
            cached_release: Some(UpdateInfo {
                current_version: "0.1.4".into(),
                latest_version: "0.2.0".into(),
                has_update: true,
                release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0".into(),
                notes: "## Highlights\n- Better updater".into(),
                exe_url: "https://example.com/Rainstaller.exe".into(),
                sha256_url: "https://example.com/Rainstaller.exe.sha256".into(),
                published_at: "2026-12-29T00:00:00Z".into(),
            }),
            last_check_unix: Some(1_767_000_000),
            last_check_ok: true,
            announced_version: Some("0.2.0".into()),
            pending: Some(PendingUpdate {
                version: "0.2.0".into(),
                sha256: "a".repeat(64),
                size_bytes: 12_345_678,
                exe_filename: "Rainstaller-0.2.0.exe".into(),
                notes: "## Highlights\n- Better updater".into(),
                published_at: Some("2026-12-29T00:00:00Z".into()),
                release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0".into(),
            }),
            applied: Some(AppliedUpdate {
                version: "0.1.4".into(),
                notes: "Previous release".into(),
                published_at: None,
            }),
        };

        store.save_async(&state).await.expect("save updater state");
        assert_eq!(store.load(), state);
        assert_eq!(store.load_async().await, state);

        // Safe pending exe path stays inside updates_dir and rejects traversal.
        let valid_pending = state.pending.as_ref().expect("pending");
        assert_eq!(
            store.pending_exe_path(valid_pending),
            store.updates_dir().join("Rainstaller-0.2.0.exe")
        );
        let traversal_pending = PendingUpdate {
            exe_filename: "..\\..\\evil.exe".into(),
            ..valid_pending.clone()
        };
        let traversal_path = store.pending_exe_path(&traversal_pending);
        assert!(traversal_path.starts_with(store.updates_dir()));
        assert_ne!(traversal_path, store.updates_dir());
        assert_eq!(
            traversal_path,
            store.updates_dir().join(INVALID_PENDING_EXE_NAME)
        );

        // Reject Windows NTFS alternate data streams (`:`) and NUL bytes (`\0`).
        for unsafe_name in [
            "Rainstaller-0.2.0.exe:ads",
            "C:evil.exe",
            "Rainstaller-0.2.0.exe\0.txt",
        ] {
            let bad = PendingUpdate {
                exe_filename: unsafe_name.into(),
                ..valid_pending.clone()
            };
            assert_eq!(
                store.pending_exe_path(&bad),
                store.updates_dir().join(INVALID_PENDING_EXE_NAME),
                "expected unsafe filename {unsafe_name:?} to be rejected"
            );
        }

        // Corrupt JSON recovers cleanly to default instead of failing.
        fs::write(store.state_path(), "{ not valid json").expect("write corrupt json");
        assert_eq!(store.load(), UpdaterCacheState::default());
        assert_eq!(store.load_async().await, UpdaterCacheState::default());
    }

    #[tokio::test]
    async fn updater_store_cleanup_removes_older_cached_exes_and_preserves_active_file() {
        let dir = TempDir::new().expect("temp dir");
        let updates_dir = dir.path().join("updates");
        fs::create_dir_all(&updates_dir).expect("create updates dir");
        let store = UpdaterStore::new(updates_dir.clone());

        store
            .save(&UpdaterCacheState::default())
            .expect("save state.json");
        fs::write(updates_dir.join("Rainstaller-0.1.3.exe"), b"old").expect("write old exe");
        fs::write(updates_dir.join("Rainstaller-0.2.0.exe"), b"active").expect("write active exe");
        fs::write(updates_dir.join("Rainstaller-0.2.0.exe.part"), b"partial")
            .expect("write stale part");
        fs::write(updates_dir.join("other.part"), b"other part").expect("write other part");
        fs::write(updates_dir.join("notes.txt"), b"keep unrelated").expect("write unrelated");

        store
            .cleanup_old_cached_exes_async(Some("Rainstaller-0.2.0.exe"))
            .await;

        assert!(store.state_path().exists(), "state.json must be preserved");
        assert!(
            updates_dir.join("Rainstaller-0.2.0.exe").exists(),
            "active cached exe must be preserved"
        );
        assert!(
            !updates_dir.join("Rainstaller-0.1.3.exe").exists(),
            "older cached exe must be removed"
        );
        assert!(
            !updates_dir.join("Rainstaller-0.2.0.exe.part").exists(),
            "stale .part file must be removed"
        );
        assert!(
            !updates_dir.join("other.part").exists(),
            "stale .part file must be removed"
        );
        assert!(
            updates_dir.join("notes.txt").exists(),
            "unrelated file must be preserved"
        );
    }

    #[tokio::test]
    async fn updater_store_update_async_preserves_concurrent_disjoint_mutations() {
        let dir = TempDir::new().expect("temp dir");
        let store = UpdaterStore::new(dir.path().join("updates"));

        let pending = PendingUpdate {
            version: "v0.2.0".into(),
            sha256: "c".repeat(64),
            size_bytes: 2048,
            exe_filename: "Rainstaller-0.2.0.exe".into(),
            notes: "Notes".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
            release_url: "https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0".into(),
        };
        let pending_for_task = pending.clone();

        let (r1, r2, r3) = tokio::join!(
            store.update_async(|state| {
                state.etag = Some("\"etag-concurrent\"".into());
                state.last_check_unix = Some(1_767_111_111);
                state.last_check_ok = true;
            }),
            store.update_async(|state| {
                state.announced_version = Some("0.2.0".into());
            }),
            store.update_async(move |state| {
                state.pending = Some(pending_for_task);
            }),
        );
        r1.expect("etag update");
        r2.expect("announced update");
        r3.expect("pending update");

        let final_state = store.load_async().await;
        assert_eq!(final_state.etag.as_deref(), Some("\"etag-concurrent\""));
        assert_eq!(final_state.last_check_unix, Some(1_767_111_111));
        assert!(final_state.last_check_ok);
        assert_eq!(final_state.announced_version.as_deref(), Some("0.2.0"));
        assert_eq!(final_state.pending, Some(pending));
    }
}
