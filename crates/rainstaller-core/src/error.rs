use std::{io, path::PathBuf};

use thiserror::Error;

/// Structured error type shared across `rainstaller-core` and frontends.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("operation cancelled")]
    Cancelled,
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("validation error: {message}")]
    Validation {
        message: String,
        details: Option<serde_json::Value>,
    },
    #[error("unsupported schema version {found} (supported: {supported}): {message}")]
    SchemaUnsupported {
        found: u32,
        supported: u32,
        message: String,
    },
    #[error("not found ({resource}): {message}")]
    NotFound { resource: String, message: String },
    #[error("busy: {0}")]
    Busy(String),
    #[error("conflict on {path} between {mod_id} and {conflict_mod_id}")]
    Conflict {
        mod_id: String,
        conflict_mod_id: String,
        path: String,
    },
    #[error("mod {mod_id} conflicts with enabled mod(s): {conflict_ids:?}")]
    ModConflict {
        mod_id: String,
        conflict_ids: Vec<String>,
    },
    #[error("mod {mod_id} is required by: {dependents:?}")]
    Dependents {
        mod_id: String,
        dependents: Vec<String>,
    },
    #[error("mod {mod_id} has missing dependencies: {missing_deps:?}")]
    MissingDeps {
        mod_id: String,
        missing_deps: Vec<String>,
        disabled_deps: Vec<String>,
        not_installed: Vec<String>,
    },
    #[error("enabled mods exist for {game_id} (deployed: {deployed_root}, target: {target_root})")]
    EnabledModsExist {
        game_id: String,
        deployed_root: PathBuf,
        target_root: PathBuf,
    },
    #[error("missing executable {executable} for {game_id} at {path}")]
    GameExeMissing {
        game_id: String,
        path: PathBuf,
        executable: String,
    },
    #[error("sha256 mismatch for {mod_id}: expected {expected}, got {actual}")]
    Sha256Mismatch {
        mod_id: String,
        expected: String,
        actual: String,
    },
    #[error("unsafe entry {entry}: {reason}")]
    UnsafeEntry { entry: String, reason: String },
    #[error("game {game_id} is running ({executable}, PID {pid})")]
    GameRunning {
        game_id: String,
        executable: String,
        pid: u32,
    },
    #[error("file is locked: {path}: {source}")]
    FileLocked {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("network error: {0}")]
    Network(String),
    #[error("archive error: {0}")]
    Archive(String),
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("background task failed: {0}")]
    TaskJoin(#[from] tokio::task::JoinError),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cancelled => "ERR_CANCELLED",
            Self::InvalidInput(_) | Self::Validation { .. } => "ERR_VALIDATION",
            Self::SchemaUnsupported { .. } => "ERR_SCHEMA_UNSUPPORTED",
            Self::NotFound { .. } => "ERR_NOT_FOUND",
            Self::Busy(_) => "ERR_BUSY",
            Self::Conflict { .. } => "ERR_CONFLICT",
            Self::ModConflict { .. } => "ERR_MOD_CONFLICT",
            Self::Dependents { .. } => "ERR_DEPENDENTS",
            Self::MissingDeps { .. } => "ERR_MISSING_DEPS",
            Self::EnabledModsExist { .. } => "ERR_ENABLED_MODS_EXIST",
            Self::GameExeMissing { .. } => "ERR_GAME_EXE_MISSING",
            Self::Sha256Mismatch { .. } => "ERR_SHA256_MISMATCH",
            Self::UnsafeEntry { .. } => "ERR_UNSAFE_ENTRY",
            Self::GameRunning { .. } => "ERR_GAME_RUNNING",
            Self::FileLocked { .. } => "ERR_FILE_LOCKED",
            Self::Network(_) => "ERR_NETWORK",
            Self::Archive(_) => "ERR_ARCHIVE",
            Self::Io(_) => "ERR_IO",
            Self::TaskJoin(_) => "ERR_TASK_JOIN",
        }
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

pub fn map_io_error(err: io::Error, path: impl Into<PathBuf>) -> AppError {
    #[cfg(windows)]
    {
        if matches!(err.raw_os_error(), Some(32 | 33)) {
            return AppError::FileLocked {
                path: path.into(),
                source: err,
            };
        }
    }
    #[cfg(not(windows))]
    let _ = path;

    AppError::Io(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_match_contract() {
        let cases: Vec<(AppError, &str)> = vec![
            (AppError::Cancelled, "ERR_CANCELLED"),
            (AppError::InvalidInput("bad".into()), "ERR_VALIDATION"),
            (
                AppError::Validation {
                    message: "bad".into(),
                    details: None,
                },
                "ERR_VALIDATION",
            ),
            (
                AppError::SchemaUnsupported {
                    found: 3,
                    supported: 2,
                    message: "too new".into(),
                },
                "ERR_SCHEMA_UNSUPPORTED",
            ),
            (
                AppError::NotFound {
                    resource: "mod".into(),
                    message: "missing".into(),
                },
                "ERR_NOT_FOUND",
            ),
            (AppError::Busy("locked".into()), "ERR_BUSY"),
            (
                AppError::Conflict {
                    mod_id: "a".into(),
                    conflict_mod_id: "b".into(),
                    path: "x.dll".into(),
                },
                "ERR_CONFLICT",
            ),
            (
                AppError::ModConflict {
                    mod_id: "a".into(),
                    conflict_ids: vec!["b".into()],
                },
                "ERR_MOD_CONFLICT",
            ),
            (
                AppError::Dependents {
                    mod_id: "a".into(),
                    dependents: vec!["b".into()],
                },
                "ERR_DEPENDENTS",
            ),
            (
                AppError::MissingDeps {
                    mod_id: "a".into(),
                    missing_deps: vec!["dep".into()],
                    disabled_deps: vec![],
                    not_installed: vec!["dep".into()],
                },
                "ERR_MISSING_DEPS",
            ),
            (
                AppError::EnabledModsExist {
                    game_id: "ror2".into(),
                    deployed_root: PathBuf::from("a"),
                    target_root: PathBuf::from("b"),
                },
                "ERR_ENABLED_MODS_EXIST",
            ),
            (
                AppError::GameExeMissing {
                    game_id: "ror2".into(),
                    path: PathBuf::from("C:/Game"),
                    executable: "Game.exe".into(),
                },
                "ERR_GAME_EXE_MISSING",
            ),
            (
                AppError::Sha256Mismatch {
                    mod_id: "a".into(),
                    expected: "111".into(),
                    actual: "222".into(),
                },
                "ERR_SHA256_MISMATCH",
            ),
            (
                AppError::UnsafeEntry {
                    entry: "../evil".into(),
                    reason: "traversal".into(),
                },
                "ERR_UNSAFE_ENTRY",
            ),
            (
                AppError::GameRunning {
                    game_id: "ror2".into(),
                    executable: "Risk of Rain 2.exe".into(),
                    pid: 4242,
                },
                "ERR_GAME_RUNNING",
            ),
            (
                AppError::FileLocked {
                    path: PathBuf::from("C:/Game/a.dll"),
                    source: io::Error::other("locked"),
                },
                "ERR_FILE_LOCKED",
            ),
            (AppError::Network("timeout".into()), "ERR_NETWORK"),
            (AppError::Archive("corrupt".into()), "ERR_ARCHIVE"),
            (AppError::Io(io::Error::other("disk")), "ERR_IO"),
        ];

        for (err, expected) in cases {
            assert_eq!(err.code(), expected, "unexpected code for {err:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn map_io_error_maps_windows_lock_codes() {
        for raw_code in [32, 33] {
            let err = map_io_error(io::Error::from_raw_os_error(raw_code), "C:/Game/mod.dll");
            assert_eq!(err.code(), "ERR_FILE_LOCKED");
            assert!(
                matches!(err, AppError::FileLocked { ref path, .. } if path == PathBuf::from("C:/Game/mod.dll").as_path()),
                "got {err:?}"
            );
        }

        let other = map_io_error(io::Error::from_raw_os_error(2), "C:/Game/missing.dll");
        assert_eq!(other.code(), "ERR_IO");
        assert!(matches!(other, AppError::Io(_)));
    }

    #[tokio::test]
    async fn task_join_error_code_matches_contract() {
        let handle = tokio::spawn(async {
            std::future::pending::<()>().await;
        });
        handle.abort();
        let join_err = handle
            .await
            .expect_err("aborted task must produce JoinError");
        let err: AppError = join_err.into();
        assert_eq!(err.code(), "ERR_TASK_JOIN");
        assert!(matches!(err, AppError::TaskJoin(_)));
    }
}
