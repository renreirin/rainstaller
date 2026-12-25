pub mod catalog;
pub mod config;
pub mod deploy;
pub mod download;
pub mod error;
pub mod extract;
pub mod platform;
pub mod state;
pub mod steam;

pub use error::{AppError, Result};

use std::{
    fs,
    io,
    path::{Path, PathBuf},
};

use tokio_util::sync::CancellationToken;

/// Zero-vault staging directory rooted at `<GameDir>\.rainstaller\tmp\<op-id>\`.
/// Removes `<op-id>` on explicit cleanup, normal return, error, or unwind.
pub struct StageDir {
    path: PathBuf,
    cleaned: bool,
}

impl StageDir {
    pub fn create(game_dir: &Path, op_id: &str) -> Result<Self> {
        if op_id.is_empty()
            || op_id.contains(['/', '\\', '\0'])
            || op_id.contains("..")
            || op_id == "."
        {
            return Err(AppError::InvalidInput("invalid op_id".into()));
        }
        let path = game_dir.join(".rainstaller").join("tmp").join(op_id);
        fs::create_dir_all(&path)?;
        Ok(Self {
            path,
            cleaned: false,
        })
    }

    pub async fn create_async(game_dir: PathBuf, op_id: String) -> Result<Self> {
        tokio::task::spawn_blocking(move || Self::create(&game_dir, &op_id)).await?
    }

    pub async fn create_cancellable(
        game_dir: PathBuf,
        op_id: String,
        token: &CancellationToken,
    ) -> Result<Self> {
        if token.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let token_bg = token.clone();
        let mut handle = tokio::task::spawn_blocking(move || {
            if token_bg.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            let stage = Self::create(&game_dir, &op_id)?;
            if token_bg.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            Ok(stage)
        });
        tokio::select! {
            biased;
            _ = token.cancelled() => {
                if let Ok(Ok(stage)) = handle.await {
                    let _ = stage.cleanup_async().await;
                }
                Err(AppError::Cancelled)
            }
            res = &mut handle => res?,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cleanup(mut self) -> Result<()> {
        self.cleaned = true;
        match fs::remove_dir_all(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::Io(err)),
        }
    }

    pub async fn cleanup_async(self) -> Result<()> {
        tokio::task::spawn_blocking(move || self.cleanup()).await?
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        if !self.cleaned {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_test_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join(format!("test-stage-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create test root");
        dir
    }

    #[test]
    fn stage_dir_rejects_invalid_op_ids() {
        let root = unique_test_dir("invalid");
        for bad in ["", ".", "..", "a/b", "a\\b", "../escape", "a\0b"] {
            let err = StageDir::create(&root, bad)
                .err()
                .expect("invalid op_id must fail");
            assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_dir_explicit_cleanup_removes_directory() {
        let root = unique_test_dir("cleanup");
        let stage = StageDir::create(&root, "op-001").expect("create stage");
        let stage_path = stage.path().to_path_buf();
        assert_eq!(stage_path, root.join(".rainstaller").join("tmp").join("op-001"));
        fs::write(stage_path.join("payload.bin"), b"data").expect("write payload");
        stage.cleanup().expect("cleanup stage");
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_dir_drop_removes_directory() {
        let root = unique_test_dir("drop");
        let stage_path = {
            let stage = StageDir::create(&root, "op-002").expect("create stage");
            let path = stage.path().to_path_buf();
            fs::write(path.join("partial.bin"), b"partial").expect("write partial");
            assert!(path.exists());
            path
        };
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stage_dir_create_and_cleanup_async() {
        let root = unique_test_dir("async");
        let stage = StageDir::create_async(root.clone(), "op-async".into())
            .await
            .expect("create async");
        let stage_path = stage.path().to_path_buf();
        assert!(stage_path.exists());
        stage.cleanup_async().await.expect("cleanup async");
        assert!(!stage_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stage_dir_create_cancellable_honors_cancelled_token() {
        let root = unique_test_dir("cancel");
        let token = CancellationToken::new();
        token.cancel();
        let err = StageDir::create_cancellable(root.clone(), "op-cancel".into(), &token)
            .await
            .err()
            .expect("cancelled token must fail");
        assert!(matches!(err, AppError::Cancelled));
        assert!(!root.join(".rainstaller").join("tmp").join("op-cancel").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
