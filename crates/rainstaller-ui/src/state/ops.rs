use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::PathBuf,
};

use rainstaller_core::{
    AppUpdateStatus, AppliedUpdate, DownloadProgress, ExportLoadoutResult, LaunchMode, LoadoutCode,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub enum PendingDialog {
    DependentDisable {
        game_id: String,
        mod_id: String,
        mod_name: String,
        dependents: Vec<String>,
        message: String,
    },
    DependentUninstall {
        game_id: String,
        mod_id: String,
        mod_name: String,
        dependents: Vec<String>,
        remove_modified_configs: bool,
        message: String,
    },
    MissingDepsEnable {
        game_id: String,
        mod_id: String,
        mod_name: String,
        missing_deps: Vec<String>,
        disabled_deps: Vec<String>,
        not_installed_deps: Vec<String>,
        message: String,
    },
    Conflict {
        game_id: String,
        mod_id: String,
        conflict_mod_id: String,
        path: String,
        message: String,
    },
    UninstallConfirm {
        game_id: String,
        mod_id: String,
        mod_name: String,
        modified_configs: Vec<String>,
        remove_modified_configs: bool,
    },
    FolderSwitch {
        game_id: String,
        deployed_root: Option<PathBuf>,
        target_path: Option<PathBuf>,
        message: String,
    },
    UnmanagedNotice {
        title: String,
        notices: Vec<String>,
    },
    FileLocked {
        game_id: String,
        path: PathBuf,
        message: String,
    },
    GameRunning {
        game_id: String,
        game_name: String,
        executable: String,
        pid: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateDialogMode {
    Update,
    WhatsNew {
        applied: AppliedUpdate,
        just_updated: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadoutProgressState {
    pub step: usize,
    pub total: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadoutApplyFeedback {
    Cancelled(String),
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportLoadoutState {
    pub input_text: String,
    pub decode_error: Option<String>,
    pub decoded: Option<LoadoutCode>,
    pub keep_extra_mods: bool,
    pub applying: bool,
    pub progress: Option<LoadoutProgressState>,
    pub apply_feedback: Option<LoadoutApplyFeedback>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOptionsDialogState {
    pub game_id: String,
    pub game_name: String,
    pub has_steam_app_id: bool,
    pub steam_managed: Option<bool>,
    pub mode: LaunchMode,
    pub args_text: String,
    pub first_run_prompt: bool,
    pub saving: bool,
    pub probe_seq: u64,
}

pub fn copy_loadout_toast_message(game_name: &str, res: &ExportLoadoutResult) -> String {
    let mod_noun = if res.included_count == 1 {
        "mod"
    } else {
        "mods"
    };
    if res.skipped_unlisted == 0 {
        format!(
            "Copied {game_name} loadout ({} {mod_noun})",
            res.included_count
        )
    } else {
        format!(
            "Copied {game_name} loadout ({} {mod_noun}; {} unlisted skipped)",
            res.included_count, res.skipped_unlisted
        )
    }
}

/// Strips surrounding whitespace and leading `v`/`V` prefixes so `"v0.1.5"` and `"0.1.5"` match.
pub fn normalize_version_tag(raw: &str) -> &str {
    raw.trim().trim_start_matches(['v', 'V']).trim()
}

/// Returns `true` iff `dismissed` matches `version` after normalizing leading `v`/`V`.
pub fn is_update_dismissed(dismissed: Option<&str>, version: &str) -> bool {
    let Some(dismissed) = dismissed else {
        return false;
    };
    let d = normalize_version_tag(dismissed);
    let v = normalize_version_tag(version);
    !d.is_empty() && !v.is_empty() && d.eq_ignore_ascii_case(v)
}

/// Determines whether the status bar update pill should be shown for the current update status.
pub fn should_show_update_pill(status: &AppUpdateStatus, dismissed: Option<&str>) -> bool {
    match status {
        AppUpdateStatus::Available(info) => {
            info.has_update && !is_update_dismissed(dismissed, &info.latest_version)
        }
        AppUpdateStatus::Downloading { info, .. } => {
            !is_update_dismissed(dismissed, &info.latest_version)
        }
        AppUpdateStatus::Ready(pending) => !is_update_dismissed(dismissed, &pending.version),
        AppUpdateStatus::Idle
        | AppUpdateStatus::Checking
        | AppUpdateStatus::UpToDate { .. }
        | AppUpdateStatus::Installing
        | AppUpdateStatus::Failed { .. } => false,
    }
}

/// Determines whether an incoming `CoreEvent::AppUpdateStatus` should replace `current`.
/// Blocks stale or overlapping background-check statuses during active downloads/installs
/// and prevents non-retryable check failures from wiping out a verified `Ready` update.
pub fn should_apply_incoming_update_status(
    current: &AppUpdateStatus,
    incoming: &AppUpdateStatus,
) -> bool {
    match current {
        AppUpdateStatus::Downloading { .. } => matches!(
            incoming,
            AppUpdateStatus::Downloading { .. }
                | AppUpdateStatus::Ready(_)
                | AppUpdateStatus::Installing
                | AppUpdateStatus::Failed {
                    retryable_info: Some(_),
                    ..
                }
        ),
        AppUpdateStatus::Installing => matches!(
            incoming,
            AppUpdateStatus::Installing | AppUpdateStatus::Failed { .. }
        ),
        AppUpdateStatus::Ready(_) => !matches!(
            incoming,
            AppUpdateStatus::Failed {
                retryable_info: None,
                ..
            }
        ),
        AppUpdateStatus::Idle
        | AppUpdateStatus::Checking
        | AppUpdateStatus::UpToDate { .. }
        | AppUpdateStatus::Available(_)
        | AppUpdateStatus::Failed { .. } => true,
    }
}

/// Determines whether a once-per-version update toast should fire for `status`.
pub fn should_announce_update(
    status: &AppUpdateStatus,
    auto_download: bool,
    dismissed: Option<&str>,
    announced: Option<&str>,
) -> Option<String> {
    let version = match status {
        AppUpdateStatus::Ready(pending) => pending.version.as_str(),
        AppUpdateStatus::Available(info) if !auto_download && info.has_update => {
            info.latest_version.as_str()
        }
        _ => return None,
    };
    let normalized = normalize_version_tag(version);
    if normalized.is_empty()
        || is_update_dismissed(dismissed, normalized)
        || is_update_dismissed(announced, normalized)
    {
        return None;
    }
    Some(normalized.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatedLaunchOutcome {
    OpenWhatsNew(AppliedUpdate),
    ShowToast(String),
    None,
}

/// Resolves the post-update `--updated` startup action, ignoring missing or mismatched versions.
pub fn resolve_updated_launch(
    launched_after_update: bool,
    applied: Option<AppliedUpdate>,
    current_version: &str,
    show_whats_new: bool,
) -> UpdatedLaunchOutcome {
    if !launched_after_update {
        return UpdatedLaunchOutcome::None;
    }
    let Some(applied) = applied else {
        return UpdatedLaunchOutcome::None;
    };
    if !is_update_dismissed(Some(&applied.version), current_version) {
        return UpdatedLaunchOutcome::None;
    }
    if show_whats_new {
        UpdatedLaunchOutcome::OpenWhatsNew(applied)
    } else {
        UpdatedLaunchOutcome::ShowToast(format!(
            "Updated to Rainstaller v{}",
            normalize_version_tag(current_version)
        ))
    }
}

#[derive(Clone, Debug)]
pub struct ModOpState {
    pub game_id: String,
    pub stage: String,
    pub percent: f64,
    pub message: String,
    pub progress: Option<DownloadProgress>,
}

fn clamp_percent(percent: f64) -> f64 {
    if percent.is_finite() {
        percent.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

#[derive(Default)]
pub struct OpsModel {
    busy_mods: BTreeMap<String, ModOpState>,
    tokens: BTreeMap<String, (CancellationToken, String)>,
    active_game_ops: BTreeMap<String, usize>,
    launching_games: BTreeSet<String>,
    pending_launch_options_saves: HashSet<String>,
    update_all_tokens: BTreeMap<String, CancellationToken>,
}

impl OpsModel {
    pub fn new() -> Self {
        Self::default()
    }

    fn decrement_game_op(&mut self, game_id: &str) {
        if let Some(count) = self.active_game_ops.get_mut(game_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.active_game_ops.remove(game_id);
            }
        }
    }

    fn prune_inactive_ops(&mut self) {
        let has_any_active = !self.active_game_ops.is_empty();
        self.busy_mods.retain(|_, op| {
            if op.game_id.is_empty() {
                has_any_active
            } else {
                self.active_game_ops.contains_key(&op.game_id)
            }
        });
    }

    pub fn begin_op(
        &mut self,
        game_id: String,
        mod_id: String,
        stage: &str,
        message: &str,
    ) -> CancellationToken {
        let token = CancellationToken::new();
        if let Some((prev_tok, prev_gid)) = self
            .tokens
            .insert(mod_id.clone(), (token.clone(), game_id.clone()))
        {
            prev_tok.cancel();
            self.decrement_game_op(&prev_gid);
        }
        *self.active_game_ops.entry(game_id.clone()).or_insert(0) += 1;
        self.busy_mods.insert(
            mod_id,
            ModOpState {
                game_id,
                stage: stage.to_string(),
                percent: 0.0,
                message: message.to_string(),
                progress: None,
            },
        );
        token
    }

    pub fn begin_game_op(&mut self, game_id: &str) {
        *self.active_game_ops.entry(game_id.to_string()).or_insert(0) += 1;
    }

    pub fn finish_game_op(&mut self, game_id: &str) {
        self.decrement_game_op(game_id);
        self.prune_inactive_ops();
    }

    pub fn finish_op(&mut self, mod_id: &str) {
        self.busy_mods.remove(mod_id);
        if let Some((_, game_id)) = self.tokens.remove(mod_id) {
            self.decrement_game_op(&game_id);
            self.prune_inactive_ops();
        }
    }

    pub fn cancel_local(&self, mod_id: &str) -> bool {
        if let Some((token, _)) = self.tokens.get(mod_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn apply_download_progress(&mut self, progress: DownloadProgress) {
        let percent = clamp_percent(progress.percent);
        let mod_id = progress.mod_id.clone();
        if let Some(entry) = self.busy_mods.get_mut(&mod_id) {
            entry.stage = "downloading".to_string();
            entry.percent = percent;
            entry.progress = Some(progress);
            return;
        }
        if self.active_game_ops.is_empty() {
            return;
        }
        let inferred_game_id = if self.active_game_ops.len() == 1 {
            self.active_game_ops
                .keys()
                .next()
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        self.busy_mods.insert(
            mod_id,
            ModOpState {
                game_id: inferred_game_id,
                stage: "downloading".to_string(),
                percent,
                message: String::new(),
                progress: Some(progress),
            },
        );
    }

    pub fn apply_mod_op(
        &mut self,
        game_id: String,
        mod_id: String,
        stage: String,
        percent: f64,
        message: String,
    ) {
        if matches!(
            stage.to_ascii_lowercase().as_str(),
            "done" | "error" | "failed" | "cancelled" | "canceled"
        ) {
            self.busy_mods.remove(&mod_id);
            return;
        }
        if !self.active_game_ops.contains_key(&game_id) {
            return;
        }
        let clamped = clamp_percent(percent);
        let keep_progress = stage.eq_ignore_ascii_case("downloading");
        let entry = self.busy_mods.entry(mod_id).or_insert_with(|| ModOpState {
            game_id: game_id.clone(),
            stage: stage.clone(),
            percent: clamped,
            message: message.clone(),
            progress: None,
        });
        if !game_id.is_empty() {
            entry.game_id = game_id;
        }
        entry.stage = stage;
        entry.percent = clamped;
        entry.message = message;
        if !keep_progress {
            entry.progress = None;
        }
    }

    #[cfg(test)]
    pub fn is_busy(&self, mod_id: &str) -> bool {
        self.busy_mods.contains_key(mod_id)
    }

    #[cfg(test)]
    pub fn op_for(&self, mod_id: &str) -> Option<&ModOpState> {
        self.busy_mods.get(mod_id)
    }

    pub fn op_for_game(&self, game_id: &str, mod_id: &str) -> Option<&ModOpState> {
        self.busy_mods
            .get(mod_id)
            .filter(|op| op.game_id.is_empty() || op.game_id == game_id)
    }

    pub fn has_active_game_op(&self, game_id: &str) -> bool {
        self.active_game_ops.contains_key(game_id)
    }

    pub fn is_game_locked(&self, game_id: &str) -> bool {
        self.has_active_game_op(game_id) || self.is_launching(game_id)
    }

    pub fn begin_update_all(&mut self, game_id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        if let Some(prev) = self
            .update_all_tokens
            .insert(game_id.to_string(), token.clone())
        {
            prev.cancel();
            self.decrement_game_op(game_id);
        }
        self.begin_game_op(game_id);
        token
    }

    pub fn cancel_update_all(&self, game_id: &str) -> bool {
        if let Some(token) = self.update_all_tokens.get(game_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn finish_update_all(&mut self, game_id: &str) {
        if self.update_all_tokens.remove(game_id).is_some() {
            self.finish_game_op(game_id);
        }
    }

    pub fn is_updating_all(&self, game_id: &str) -> bool {
        self.update_all_tokens.contains_key(game_id)
    }

    pub fn is_cancelling_update_all(&self, game_id: &str) -> bool {
        self.update_all_tokens
            .get(game_id)
            .is_some_and(CancellationToken::is_cancelled)
    }

    pub fn start_launching(&mut self, game_id: &str) {
        self.launching_games.insert(game_id.to_string());
    }

    pub fn finish_launching(&mut self, game_id: &str) {
        self.launching_games.remove(game_id);
    }

    pub fn is_launching(&self, game_id: &str) -> bool {
        self.launching_games.contains(game_id)
    }

    pub fn mark_launch_options_saving(&mut self, game_id: &str) {
        self.pending_launch_options_saves
            .insert(game_id.to_string());
    }

    pub fn clear_launch_options_saving(&mut self, game_id: &str) {
        self.pending_launch_options_saves.remove(game_id);
    }

    pub fn is_launch_options_saving(&self, game_id: &str) -> bool {
        self.pending_launch_options_saves.contains(game_id)
    }

    pub fn active_summary(&self) -> (usize, Option<f64>) {
        if self.busy_mods.is_empty() {
            return (0, None);
        }
        let count = self.busy_mods.len();
        let sum: f64 = self.busy_mods.values().map(|op| op.percent).sum();
        (count, Some(sum / count as f64))
    }
}
