use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{App, KeyBinding};
#[cfg(test)]
use rainstaller_core::UpdateInfo;
use rainstaller_core::{
    AppUpdateStatus, AppliedUpdate, Catalog, CatalogMeta, CatalogSource, Config, CoreEngine,
    DetectResult, DownloadProgress, ExportLoadoutResult, Game, GameState, InstalledMod,
    LoadoutCode, ModStatus, VerifyResult,
};
use tokio_util::sync::CancellationToken;

use crate::theme::{BackdropMode, ThemePreference};

gpui_kit::actions!(
    rainstaller,
    [
        RefreshCatalog,
        OpenSettings,
        FocusSearch,
        QuickSearch,
        DismissOverlay,
        ToggleSidebar,
        OpenHome,
        PlayActiveGame,
        SelectGame1,
        SelectGame2,
        SelectGame3,
        SelectGame4,
        SelectGame5,
        SelectGame6,
        SelectGame7,
        SelectGame8,
        SelectGame9,
        ModListUp,
        ModListDown,
        ModListToggle,
        ModListInspect,
    ]
);

pub const APP_KEY_CONTEXT: &str = "Rainstaller";

/// Register application-scoped keyboard shortcuts.
pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-r", RefreshCatalog, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-r", RefreshCatalog, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-,", OpenSettings, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-f", FocusSearch, Some(APP_KEY_CONTEXT)),
        KeyBinding::new(
            "/",
            QuickSearch,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new("escape", DismissOverlay, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-b", ToggleSidebar, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-0", OpenHome, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-0", OpenHome, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-1", SelectGame1, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-1", SelectGame1, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-2", SelectGame2, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-2", SelectGame2, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-3", SelectGame3, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-3", SelectGame3, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-4", SelectGame4, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-4", SelectGame4, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-5", SelectGame5, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-5", SelectGame5, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-6", SelectGame6, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-6", SelectGame6, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-7", SelectGame7, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-7", SelectGame7, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-8", SelectGame8, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-8", SelectGame8, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("ctrl-9", SelectGame9, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("cmd-9", SelectGame9, Some(APP_KEY_CONTEXT)),
        KeyBinding::new("f5", PlayActiveGame, Some(APP_KEY_CONTEXT)),
        KeyBinding::new(
            "up",
            ModListUp,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "down",
            ModListDown,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "space",
            ModListToggle,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
        KeyBinding::new(
            "enter",
            ModListInspect,
            Some("Rainstaller && !Input && !FlyoutMenu"),
        ),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalShortcutInput {
    SlashSearch,
    CtrlZero,
    CtrlDigit(usize),
    PlayGame,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlobalShortcutAction {
    FocusSearch,
    OpenHome,
    SelectGame(String),
    PlayGame(String),
}

pub fn resolve_global_shortcut(
    input: GlobalShortcutInput,
    active_view: WorkspaceView,
    search_focused: bool,
    dialog_open: bool,
    games: &[Game],
    active_game_id: Option<&str>,
    can_play_active: bool,
) -> Option<GlobalShortcutAction> {
    if dialog_open {
        return None;
    }
    match input {
        GlobalShortcutInput::SlashSearch => {
            if active_view == WorkspaceView::Game && !search_focused {
                Some(GlobalShortcutAction::FocusSearch)
            } else {
                None
            }
        }
        GlobalShortcutInput::CtrlZero => Some(GlobalShortcutAction::OpenHome),
        GlobalShortcutInput::CtrlDigit(digit) => {
            if digit == 0 {
                return None;
            }
            games
                .get(digit - 1)
                .map(|g| GlobalShortcutAction::SelectGame(g.id.clone()))
        }
        GlobalShortcutInput::PlayGame => {
            if active_view == WorkspaceView::Game && can_play_active {
                active_game_id.map(|id| GlobalShortcutAction::PlayGame(id.to_string()))
            } else {
                None
            }
        }
    }
}

/// Preserves the last valid non-minimized bounds when minimized or given degenerate geometry.
pub fn next_persisted_window_bounds(
    previous: Option<rainstaller_core::WindowBounds>,
    current: rainstaller_core::WindowBounds,
    is_minimized: bool,
) -> Option<rainstaller_core::WindowBounds> {
    if is_minimized
        || !current.x.is_finite()
        || !current.y.is_finite()
        || !current.width.is_finite()
        || !current.height.is_finite()
        || current.width <= 0.0
        || current.height <= 0.0
    {
        return previous;
    }
    Some(current)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModRowKeyInput {
    Up,
    Down,
    Space,
    Enter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModRowKeyAction {
    MoveFocus { mod_id: String, index: usize },
    ToggleOrInstall(String),
    Inspect(String),
}

pub fn step_focused_mod(
    visible_ids: &[String],
    current: Option<&str>,
    delta: isize,
) -> Option<String> {
    if visible_ids.is_empty() {
        return None;
    }
    let last = visible_ids.len() - 1;
    let next_ix = match current.and_then(|id| visible_ids.iter().position(|v| v == id)) {
        Some(ix) => (ix as isize + delta).clamp(0, last as isize) as usize,
        None if delta < 0 => last,
        None => 0,
    };
    visible_ids.get(next_ix).cloned()
}

pub fn sync_focused_mod(visible_ids: &[String], current: Option<&str>) -> Option<String> {
    let id = current?;
    visible_ids.iter().find(|v| v.as_str() == id).cloned()
}

pub fn mod_row_keys_blocked(
    dialog_open: bool,
    inspector_open: bool,
    inspector_overlay: bool,
) -> bool {
    dialog_open || (inspector_open && inspector_overlay)
}

pub fn resolve_mod_row_key(
    input: ModRowKeyInput,
    active_view: WorkspaceView,
    text_input_focused: bool,
    overlay_blocking: bool,
    keyboard_nav_active: bool,
    visible_ids: &[String],
    current_focused: Option<&str>,
) -> Option<ModRowKeyAction> {
    if active_view != WorkspaceView::Game || text_input_focused || overlay_blocking {
        return None;
    }
    match input {
        ModRowKeyInput::Up | ModRowKeyInput::Down => {
            let delta = if input == ModRowKeyInput::Up { -1 } else { 1 };
            let mod_id = step_focused_mod(visible_ids, current_focused, delta)?;
            let index = visible_ids.iter().position(|id| id == &mod_id)?;
            Some(ModRowKeyAction::MoveFocus { mod_id, index })
        }
        ModRowKeyInput::Space => {
            if !keyboard_nav_active {
                return None;
            }
            let mod_id = sync_focused_mod(visible_ids, current_focused)?;
            Some(ModRowKeyAction::ToggleOrInstall(mod_id))
        }
        ModRowKeyInput::Enter => {
            if !keyboard_nav_active {
                return None;
            }
            let mod_id = sync_focused_mod(visible_ids, current_focused)?;
            Some(ModRowKeyAction::Inspect(mod_id))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WorkspaceView {
    #[default]
    Home,
    Game,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModFilter {
    #[default]
    All,
    Installed,
    Updates,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModRoleFilter {
    #[default]
    All,
    ModsOnly,
    LibrariesAndFrameworks,
}

impl ModRoleFilter {
    pub fn matches(self, item: &MergedModItem) -> bool {
        match self {
            Self::All => true,
            Self::ModsOnly => !is_library_or_framework(item.role.as_deref()),
            Self::LibrariesAndFrameworks => is_library_or_framework(item.role.as_deref()),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All types",
            Self::ModsOnly => "Mods only",
            Self::LibrariesAndFrameworks => "Frameworks & libraries",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ModStateFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    NotInstalled,
    NeedsAttention,
}

impl ModStateFilter {
    pub fn matches(self, item: &MergedModItem) -> bool {
        match self {
            Self::All => true,
            Self::Enabled => item.installed.is_some() && item.enabled,
            Self::Disabled => item.installed.is_some() && !item.enabled,
            Self::NotInstalled => item.installed.is_none(),
            Self::NeedsAttention => item.needs_attention(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Any state",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
            Self::NotInstalled => "Not installed",
            Self::NeedsAttention => "Needs attention",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FacetCounts {
    pub all_types: usize,
    pub mods_only: usize,
    pub libraries_and_frameworks: usize,
    pub all_states: usize,
    pub enabled: usize,
    pub disabled: usize,
    pub not_installed: usize,
    pub needs_attention: usize,
}

#[derive(Clone, Debug, Default)]
pub struct GameFolderInfo {
    pub override_path: Option<PathBuf>,
    pub detected: Option<DetectResult>,
    pub override_verified: bool,
}

impl GameFolderInfo {
    pub fn active_path(&self) -> Option<&Path> {
        self.override_path
            .as_deref()
            .or_else(|| self.detected.as_ref().and_then(|d| d.path.as_deref()))
    }

    pub fn is_verified(&self) -> bool {
        if self.override_path.is_some() {
            self.override_verified
        } else {
            self.detected.as_ref().is_some_and(|d| d.verified)
        }
    }

    pub fn is_override(&self) -> bool {
        self.override_path.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameCounts {
    pub all: usize,
    pub installed: usize,
    pub enabled: usize,
    pub updates: usize,
}

#[derive(Clone, Debug)]
pub struct MergedModItem {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub summary: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub version: String,
    pub installed_version: Option<String>,
    pub role: Option<String>,
    pub tags: Vec<String>,
    pub requires: Vec<String>,
    pub min_app_version: Option<String>,
    pub requires_app_update: bool,
    pub recommends: Vec<String>,
    pub active_conflicts: Vec<String>,
    pub download_size: Option<u64>,
    pub installed: Option<InstalledMod>,
    pub enabled: bool,
    pub status: ModStatus,
    pub has_update: bool,
    pub unlisted: bool,
    pub unsupported_strategy: bool,
}

impl MergedModItem {
    pub fn needs_attention(&self) -> bool {
        self.has_update
            || (self.installed.is_some() && self.status != ModStatus::Ok)
            || !self.active_conflicts.is_empty()
            || self.requires_app_update
            || self.unsupported_strategy
    }
}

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

struct ModSearchKey {
    name_lower: String,
    summary_lower: String,
    author_lower: Option<String>,
    id_lower: String,
    tags_lower: Vec<String>,
}

struct CachedMergedGame {
    revision: u64,
    counts: GameCounts,
    items: Arc<[MergedModItem]>,
    search_keys: Vec<ModSearchKey>,
}

struct CachedFilteredGame {
    game_id: String,
    revision: u64,
    filter: ModFilter,
    role_filter: ModRoleFilter,
    state_filter: ModStateFilter,
    query_trimmed: String,
    items: Arc<[MergedModItem]>,
}

#[derive(Default)]
struct DerivedModCache {
    merged_by_game: HashMap<String, CachedMergedGame>,
    filtered: Option<CachedFilteredGame>,
    #[cfg(test)]
    merged_builds: u64,
    #[cfg(test)]
    filtered_builds: u64,
}

pub struct AppModel {
    pub engine: CoreEngine,
    pub config: Config,
    pub theme_pref: ThemePreference,
    pub animations_enabled: bool,
    pub system_prefers_reduced_motion: bool,
    pub requested_backdrop: BackdropMode,
    pub effective_backdrop: BackdropMode,
    catalog: Option<Catalog>,
    pub catalog_source: CatalogSource,
    pub catalog_meta: Option<CatalogMeta>,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub offline_error: Option<String>,
    game_states: BTreeMap<String, GameState>,
    state_revision: u64,
    derived_cache: RefCell<DerivedModCache>,
    pub game_folders: BTreeMap<String, GameFolderInfo>,
    pub active_view: WorkspaceView,
    pub selected_game_id: Option<String>,
    pub selected_mod_id: Option<String>,
    pub focused_mod_id: Option<String>,
    pub keyboard_nav_active: bool,
    pub inspector_open: bool,
    pub filter: ModFilter,
    pub role_filter: ModRoleFilter,
    pub state_filter: ModStateFilter,
    pub search_query: String,
    pub verify_results: BTreeMap<String, VerifyResult>,
    pub pending_dialog: Option<PendingDialog>,
    pub update_dialog: Option<UpdateDialogMode>,
    pub import_loadout_dialog: Option<ImportLoadoutState>,
    pub app_update_status: AppUpdateStatus,
    pub announced_update_version: Option<String>,
    pub current_release_notes: Option<AppliedUpdate>,
}

impl AppModel {
    pub fn new(engine: CoreEngine) -> Self {
        Self {
            engine,
            config: Config::default(),
            theme_pref: ThemePreference::System,
            animations_enabled: true,
            system_prefers_reduced_motion: crate::theme::system_prefers_reduced_motion(),
            requested_backdrop: BackdropMode::Mica,
            effective_backdrop: BackdropMode::Mica,
            catalog: None,
            catalog_source: CatalogSource::None,
            catalog_meta: None,
            catalog_loading: false,
            catalog_error: None,
            offline_error: None,
            game_states: BTreeMap::new(),
            state_revision: 0,
            derived_cache: RefCell::new(DerivedModCache::default()),
            game_folders: BTreeMap::new(),
            active_view: WorkspaceView::Home,
            selected_game_id: None,
            selected_mod_id: None,
            focused_mod_id: None,
            keyboard_nav_active: false,
            inspector_open: false,
            filter: ModFilter::All,
            role_filter: ModRoleFilter::All,
            state_filter: ModStateFilter::All,
            search_query: String::new(),
            verify_results: BTreeMap::new(),
            pending_dialog: None,
            update_dialog: None,
            import_loadout_dialog: None,
            app_update_status: AppUpdateStatus::default(),
            announced_update_version: None,
            current_release_notes: None,
        }
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref()
    }

    pub fn game_state(&self, game_id: &str) -> Option<&GameState> {
        self.game_states.get(game_id)
    }

    #[cfg(test)]
    pub(crate) fn state_revision(&self) -> u64 {
        self.state_revision
    }

    fn invalidate_derived_cache(&mut self) {
        self.state_revision = self.state_revision.wrapping_add(1);
        let mut cache = self.derived_cache.borrow_mut();
        cache.merged_by_game.clear();
        cache.filtered = None;
    }

    pub fn set_game_state(&mut self, game_id: String, state: GameState) {
        self.game_states.insert(game_id, state);
        self.invalidate_derived_cache();
    }

    #[cfg(test)]
    pub(crate) fn catalog_mut(&mut self) -> Option<&mut Catalog> {
        self.invalidate_derived_cache();
        self.catalog.as_mut()
    }

    #[cfg(test)]
    pub(crate) fn game_state_mut(&mut self, game_id: &str) -> Option<&mut GameState> {
        self.invalidate_derived_cache();
        self.game_states.get_mut(game_id)
    }

    #[cfg(test)]
    pub(crate) fn cache_stats(&self) -> (u64, u64) {
        let cache = self.derived_cache.borrow();
        (cache.merged_builds, cache.filtered_builds)
    }

    pub fn is_dialog_open(&self) -> bool {
        self.pending_dialog.is_some()
            || self.update_dialog.is_some()
            || self.import_loadout_dialog.is_some()
    }

    pub fn enabled_catalog_mod_count(&self, game_id: &str) -> usize {
        let Some(catalog) = self.catalog.as_ref() else {
            return 0;
        };
        let Some(gs) = self.game_states.get(game_id) else {
            return 0;
        };
        let catalog_ids: BTreeSet<&str> = catalog
            .mods
            .iter()
            .filter(|m| m.game_id == game_id)
            .map(|m| m.id.as_str())
            .collect();
        gs.mods
            .values()
            .filter(|m| m.enabled && catalog_ids.contains(m.id.as_str()))
            .count()
    }

    pub fn games(&self) -> &[Game] {
        self.catalog.as_ref().map_or(&[], |c| c.games.as_slice())
    }

    /// Stores a fetched catalog and keeps `selected_game_id` valid without changing `active_view`.
    pub fn apply_catalog(&mut self, catalog: Catalog) {
        if self.selected_game_id.is_none()
            || !catalog
                .games
                .iter()
                .any(|g| Some(g.id.as_str()) == self.selected_game_id.as_deref())
        {
            self.selected_game_id = catalog.games.first().map(|g| g.id.clone());
        }
        self.catalog = Some(catalog);
        self.invalidate_derived_cache();
        self.sync_focused_mod_for_active_game();
    }

    pub fn has_active_mod_filters(&self) -> bool {
        self.role_filter != ModRoleFilter::All || self.state_filter != ModStateFilter::All
    }

    pub fn active_mod_filter_count(&self) -> usize {
        usize::from(self.role_filter != ModRoleFilter::All)
            + usize::from(self.state_filter != ModStateFilter::All)
    }

    pub fn reset_mod_filters(&mut self) -> bool {
        let changed = self.has_active_mod_filters();
        self.role_filter = ModRoleFilter::All;
        self.state_filter = ModStateFilter::All;
        changed
    }

    pub fn select_game(&mut self, game_id: &str, filter: ModFilter) -> bool {
        let changed = self.selected_game_id.as_deref() != Some(game_id);
        self.active_view = WorkspaceView::Game;
        self.selected_game_id = Some(game_id.to_string());
        self.filter = filter;
        self.reset_mod_filters();
        self.search_query.clear();
        if changed {
            self.selected_mod_id = None;
            self.focused_mod_id = None;
            self.keyboard_nav_active = false;
            self.inspector_open = false;
        } else {
            self.sync_focused_mod_for_active_game();
        }
        changed
    }

    pub fn visible_mod_ids_for_active_game(&self) -> Vec<String> {
        let Some(gid) = self.active_game().map(|g| g.id.as_str()) else {
            return Vec::new();
        };
        self.filtered_mods(gid)
            .iter()
            .map(|item| item.id.clone())
            .collect()
    }

    pub fn sync_focused_mod_for_active_game(&mut self) {
        let visible_ids = self.visible_mod_ids_for_active_game();
        self.focused_mod_id = sync_focused_mod(&visible_ids, self.focused_mod_id.as_deref());
        if self.focused_mod_id.is_none() {
            self.keyboard_nav_active = false;
        }
    }

    pub fn vanilla_snapshot_count(&self, game_id: &str) -> usize {
        self.game_states.get(game_id).map_or(0, |gs| {
            gs.vanilla_snapshot
                .iter()
                .filter(|id| gs.mods.get(*id).is_some_and(|m| !m.enabled))
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
                .len()
        })
    }

    pub fn can_play_game(&self, game_id: &str, ops: &OpsModel) -> bool {
        let folder = self.folder_info(game_id);
        folder.active_path().is_some() && folder.is_verified() && !ops.is_game_locked(game_id)
    }

    pub fn active_game(&self) -> Option<&Game> {
        let games = self.games();
        self.selected_game_id
            .as_deref()
            .and_then(|id| games.iter().find(|g| g.id == id))
            .or_else(|| games.first())
    }

    pub fn folder_info(&self, game_id: &str) -> GameFolderInfo {
        self.game_folders.get(game_id).cloned().unwrap_or_default()
    }

    fn build_merged_entry(&self, game_id: &str) -> CachedMergedGame {
        let game_state = self.game_states.get(game_id);
        let mut conflict_adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        if let Some(catalog) = &self.catalog {
            for m in catalog.mods.iter().filter(|m| m.game_id == game_id) {
                for cid in &m.conflicts {
                    conflict_adj
                        .entry(m.id.clone())
                        .or_default()
                        .insert(cid.clone());
                    conflict_adj
                        .entry(cid.clone())
                        .or_default()
                        .insert(m.id.clone());
                }
            }
        }
        if let Some(gs) = game_state {
            for m in gs.mods.values() {
                for cid in &m.conflicts {
                    conflict_adj
                        .entry(m.id.clone())
                        .or_default()
                        .insert(cid.clone());
                    conflict_adj
                        .entry(cid.clone())
                        .or_default()
                        .insert(m.id.clone());
                }
            }
        }
        let enabled_ids: BTreeSet<&str> = game_state
            .into_iter()
            .flat_map(|gs| gs.mods.iter())
            .filter(|(_, m)| m.enabled)
            .map(|(id, _)| id.as_str())
            .collect();
        let active_conflicts_for = |id: &str| -> Vec<String> {
            conflict_adj
                .get(id)
                .into_iter()
                .flat_map(|set| set.iter())
                .filter(|peer| peer.as_str() != id && enabled_ids.contains(peer.as_str()))
                .cloned()
                .collect()
        };
        let mut counts = GameCounts::default();
        let mut seen = BTreeSet::new();
        let mut paired: Vec<(MergedModItem, ModSearchKey)> = Vec::new();

        if let Some(catalog) = &self.catalog {
            for m in catalog.mods.iter().filter(|m| m.game_id == game_id) {
                seen.insert(m.id.as_str());
                counts.all += 1;
                let installed = game_state.and_then(|gs| gs.mods.get(&m.id)).cloned();
                let installed_version = installed.as_ref().map(|i| i.version.clone());
                let enabled = installed.as_ref().is_some_and(|i| i.enabled);
                let status = installed.as_ref().map_or(ModStatus::Ok, |i| i.status);
                let has_update = installed_version
                    .as_deref()
                    .is_some_and(|ver| ver != m.version);
                if installed.is_some() {
                    counts.installed += 1;
                    if enabled {
                        counts.enabled += 1;
                    }
                    if has_update {
                        counts.updates += 1;
                    }
                }
                let name = if m.name.is_empty() {
                    m.id.clone()
                } else {
                    m.name.clone()
                };
                let key = ModSearchKey {
                    name_lower: name.to_lowercase(),
                    summary_lower: m.summary.to_lowercase(),
                    author_lower: m.author.as_deref().map(str::to_lowercase),
                    id_lower: m.id.to_lowercase(),
                    tags_lower: m.tags.iter().map(|t| t.to_lowercase()).collect(),
                };
                paired.push((
                    MergedModItem {
                        id: m.id.clone(),
                        game_id: m.game_id.clone(),
                        name,
                        summary: m.summary.clone(),
                        description: m.description.clone(),
                        author: m.author.clone(),
                        version: m.version.clone(),
                        installed_version,
                        role: m.role.clone(),
                        tags: m.tags.clone(),
                        requires: m.requires.clone(),
                        min_app_version: m.min_app_version.clone(),
                        requires_app_update: m.requires_app_update,
                        recommends: m.recommends.clone(),
                        active_conflicts: active_conflicts_for(&m.id),
                        download_size: Some(m.download.size_bytes),
                        installed,
                        enabled,
                        status,
                        has_update,
                        unlisted: false,
                        unsupported_strategy: m.unsupported_strategy,
                    },
                    key,
                ));
            }
        }

        if let Some(gs) = game_state {
            for (id, inst) in &gs.mods {
                if seen.contains(id.as_str()) {
                    continue;
                }
                counts.all += 1;
                counts.installed += 1;
                if inst.enabled {
                    counts.enabled += 1;
                }
                let name = if inst.name.is_empty() {
                    inst.id.clone()
                } else {
                    inst.name.clone()
                };
                let key = ModSearchKey {
                    name_lower: name.to_lowercase(),
                    summary_lower: String::new(),
                    author_lower: None,
                    id_lower: inst.id.to_lowercase(),
                    tags_lower: Vec::new(),
                };
                paired.push((
                    MergedModItem {
                        id: inst.id.clone(),
                        game_id: inst.game_id.clone(),
                        name,
                        summary: String::new(),
                        description: None,
                        author: None,
                        version: inst.version.clone(),
                        installed_version: Some(inst.version.clone()),
                        role: (!inst.role.is_empty()).then(|| inst.role.clone()),
                        tags: Vec::new(),
                        requires: inst.requires.clone(),
                        min_app_version: None,
                        requires_app_update: false,
                        recommends: Vec::new(),
                        active_conflicts: active_conflicts_for(&inst.id),
                        download_size: None,
                        installed: Some(inst.clone()),
                        enabled: inst.enabled,
                        status: inst.status,
                        has_update: false,
                        unlisted: true,
                        unsupported_strategy: false,
                    },
                    key,
                ));
            }
        }

        paired.sort_by(|(a, ka), (b, kb)| {
            role_rank(a.role.as_deref())
                .cmp(&role_rank(b.role.as_deref()))
                .then_with(|| ka.name_lower.cmp(&kb.name_lower))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut items = Vec::with_capacity(paired.len());
        let mut search_keys = Vec::with_capacity(paired.len());
        for (item, key) in paired {
            items.push(item);
            search_keys.push(key);
        }

        CachedMergedGame {
            revision: self.state_revision,
            counts,
            items: Arc::from(items),
            search_keys,
        }
    }

    fn ensure_merged_cached(&self, game_id: &str) {
        let hit = {
            let cache = self.derived_cache.borrow();
            cache
                .merged_by_game
                .get(game_id)
                .is_some_and(|entry| entry.revision == self.state_revision)
        };
        if hit {
            return;
        }
        let built = self.build_merged_entry(game_id);
        let mut cache = self.derived_cache.borrow_mut();
        #[cfg(test)]
        {
            cache.merged_builds += 1;
        }
        cache.merged_by_game.insert(game_id.to_string(), built);
    }

    pub fn merged_mods(&self, game_id: &str) -> Arc<[MergedModItem]> {
        self.ensure_merged_cached(game_id);
        let cache = self.derived_cache.borrow();
        Arc::clone(
            &cache
                .merged_by_game
                .get(game_id)
                .expect("merged entry populated")
                .items,
        )
    }

    pub fn filtered_mods(&self, game_id: &str) -> Arc<[MergedModItem]> {
        let query_trimmed = self.search_query.trim();
        {
            let cache = self.derived_cache.borrow();
            if let Some(entry) = cache.filtered.as_ref()
                && entry.game_id == game_id
                && entry.revision == self.state_revision
                && entry.filter == self.filter
                && entry.role_filter == self.role_filter
                && entry.state_filter == self.state_filter
                && entry.query_trimmed == query_trimmed
            {
                return Arc::clone(&entry.items);
            }
        }

        self.ensure_merged_cached(game_id);
        let items: Arc<[MergedModItem]> = {
            let cache = self.derived_cache.borrow();
            let merged = cache
                .merged_by_game
                .get(game_id)
                .expect("merged entry populated");
            if self.filter == ModFilter::All
                && !self.has_active_mod_filters()
                && query_trimmed.is_empty()
            {
                Arc::clone(&merged.items)
            } else {
                let query = (!query_trimmed.is_empty()).then(|| query_trimmed.to_lowercase());
                let filtered: Vec<MergedModItem> = merged
                    .items
                    .iter()
                    .zip(merged.search_keys.iter())
                    .filter(|(item, _)| {
                        matches_tab(self.filter, item)
                            && self.role_filter.matches(item)
                            && self.state_filter.matches(item)
                    })
                    .filter(|(_, key)| query.as_deref().is_none_or(|q| matches_search_key(key, q)))
                    .map(|(item, _)| item.clone())
                    .collect();
                Arc::from(filtered)
            }
        };

        let mut cache = self.derived_cache.borrow_mut();
        #[cfg(test)]
        {
            cache.filtered_builds += 1;
        }
        cache.filtered = Some(CachedFilteredGame {
            game_id: game_id.to_string(),
            revision: self.state_revision,
            filter: self.filter,
            role_filter: self.role_filter,
            state_filter: self.state_filter,
            query_trimmed: query_trimmed.to_string(),
            items: Arc::clone(&items),
        });
        items
    }

    /// Live cross-facet counts from cached `CachedMergedGame` without per-item lowercasing.
    pub fn facet_counts(&self, game_id: &str) -> FacetCounts {
        self.ensure_merged_cached(game_id);
        let query_trimmed = self.search_query.trim();
        let query = (!query_trimmed.is_empty()).then(|| query_trimmed.to_lowercase());
        let cache = self.derived_cache.borrow();
        let merged = cache
            .merged_by_game
            .get(game_id)
            .expect("merged entry populated");
        let mut counts = FacetCounts::default();
        for (item, key) in merged.items.iter().zip(merged.search_keys.iter()) {
            if !matches_tab(self.filter, item) {
                continue;
            }
            if let Some(q) = query.as_deref()
                && !matches_search_key(key, q)
            {
                continue;
            }
            if self.state_filter.matches(item) {
                counts.all_types += 1;
                if is_library_or_framework(item.role.as_deref()) {
                    counts.libraries_and_frameworks += 1;
                } else {
                    counts.mods_only += 1;
                }
            }
            if self.role_filter.matches(item) {
                counts.all_states += 1;
                if item.installed.is_some() {
                    if item.enabled {
                        counts.enabled += 1;
                    } else {
                        counts.disabled += 1;
                    }
                } else {
                    counts.not_installed += 1;
                }
                if item.needs_attention() {
                    counts.needs_attention += 1;
                }
            }
        }
        counts
    }

    pub fn counts_for_game(&self, game_id: &str) -> GameCounts {
        self.ensure_merged_cached(game_id);
        self.derived_cache
            .borrow()
            .merged_by_game
            .get(game_id)
            .expect("merged entry populated")
            .counts
    }

    pub fn has_selected_mod(&self) -> bool {
        let (Some(game_id), Some(mod_id)) = (
            self.selected_game_id.as_deref(),
            self.selected_mod_id.as_deref(),
        ) else {
            return false;
        };
        self.game_states
            .get(game_id)
            .is_some_and(|gs| gs.mods.contains_key(mod_id))
            || self.catalog.as_ref().is_some_and(|c| {
                c.mods
                    .iter()
                    .any(|m| m.game_id == game_id && m.id == mod_id)
            })
    }

    pub fn mod_display_name(&self, game_id: &str, mod_id: &str) -> String {
        if let Some(catalog) = &self.catalog
            && let Some(m) = catalog
                .mods
                .iter()
                .find(|m| m.game_id == game_id && m.id == mod_id)
            && !m.name.is_empty()
        {
            return m.name.clone();
        }
        if let Some(inst) = self
            .game_states
            .get(game_id)
            .and_then(|gs| gs.mods.get(mod_id))
            && !inst.name.is_empty()
        {
            return inst.name.clone();
        }
        mod_id.to_string()
    }

    pub fn verify_result_key(game_id: &str, mod_id: &str) -> String {
        format!("{game_id}::{mod_id}")
    }

    pub fn verify_result(&self, game_id: &str, mod_id: &str) -> Option<&VerifyResult> {
        self.verify_results
            .get(&Self::verify_result_key(game_id, mod_id))
    }

    pub fn clear_verify_results_for_game(&mut self, game_id: &str) -> bool {
        let prefix = format!("{game_id}::");
        let before = self.verify_results.len();
        self.verify_results.retain(|k, _| !k.starts_with(&prefix));
        self.verify_results.len() != before
    }
}

fn matches_tab(filter: ModFilter, item: &MergedModItem) -> bool {
    match filter {
        ModFilter::All => true,
        ModFilter::Installed => item.installed.is_some(),
        ModFilter::Updates => item.has_update,
    }
}

fn matches_search_key(key: &ModSearchKey, query_lower: &str) -> bool {
    key.name_lower.contains(query_lower)
        || key.summary_lower.contains(query_lower)
        || key
            .author_lower
            .as_deref()
            .is_some_and(|a| a.contains(query_lower))
        || key.id_lower.contains(query_lower)
        || key.tags_lower.iter().any(|t| t.contains(query_lower))
}

pub(crate) fn is_library_or_framework(role: Option<&str>) -> bool {
    role.map(str::trim)
        .is_some_and(|r| r.eq_ignore_ascii_case("framework") || r.eq_ignore_ascii_case("library"))
}

fn role_rank(role: Option<&str>) -> u8 {
    match role.map(str::trim) {
        Some(r) if r.eq_ignore_ascii_case("framework") => 0,
        Some(r) if r.eq_ignore_ascii_case("library") => 1,
        _ => 2,
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

pub fn format_speed(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        "—".to_string()
    } else {
        format!("{}/s", format_bytes(bytes_per_sec.round() as u64))
    }
}

pub fn format_eta(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "—".to_string();
    }
    let total = seconds.round() as u64;
    if total < 60 {
        format!("{total}s")
    } else if total < 3600 {
        format!("{}m {:02}s", total / 60, total % 60)
    } else {
        format!("{}h {:02}m", total / 3600, (total % 3600) / 60)
    }
}

pub fn format_version(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        "—".to_string()
    } else if trimmed.starts_with('v') || trimmed.starts_with('V') {
        trimmed.to_string()
    } else {
        format!("v{trimmed}")
    }
}

pub fn format_stage(stage: &str) -> String {
    let trimmed = stage.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "downloading" => "Downloading".to_string(),
        "verifying" => "Verifying".to_string(),
        "extracting" => "Extracting".to_string(),
        "installing" => "Installing".to_string(),
        "enabling" => "Enabling".to_string(),
        "disabling" => "Disabling".to_string(),
        "uninstalling" => "Uninstalling".to_string(),
        "updating" => "Updating".to_string(),
        "repairing" => "Repairing".to_string(),
        "done" => "Done".to_string(),
        "cancelled" | "canceled" => "Cancelled".to_string(),
        "error" | "failed" => "Failed".to_string(),
        "" => "Working".to_string(),
        _ => {
            let mut chars = trimmed.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Working".to_string(),
            }
        }
    }
}

pub fn compact_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.chars().count() <= 48 {
        return raw.into_owned();
    }
    let sep = if raw.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = raw.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 4 {
        let candidate = format!(
            "{}{sep}...{sep}{}{sep}{}",
            parts[0],
            parts[parts.len() - 2],
            parts[parts.len() - 1]
        );
        if candidate.chars().count() <= 56 {
            return candidate;
        }
    }
    let chars: Vec<char> = raw.chars().collect();
    let head: String = chars[..16].iter().collect();
    let tail: String = chars[chars.len() - 24..].iter().collect();
    format!("{head}...{tail}")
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

    pub fn active_summary(&self) -> (usize, Option<f64>) {
        if self.busy_mods.is_empty() {
            return (0, None);
        }
        let count = self.busy_mods.len();
        let sum: f64 = self.busy_mods.values().map(|op| op.percent).sum();
        (count, Some(sum / count as f64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainstaller_core::{GameDetect, Mod, ModDownload, ModInstall};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_engine() -> (CoreEngine, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-ui-state-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("core engine");
        (engine, dir)
    }

    fn catalog_mod(
        id: &str,
        name: &str,
        version: &str,
        role: Option<&str>,
        summary: &str,
        author: Option<&str>,
        tags: &[&str],
    ) -> Mod {
        Mod {
            id: id.into(),
            game_id: "gtfo".into(),
            name: name.into(),
            summary: summary.into(),
            description: None,
            author: author.map(Into::into),
            version: version.into(),
            role: role.map(Into::into),
            tags: tags.iter().map(|t| (*t).into()).collect(),
            min_app_version: None,
            requires: vec![],
            conflicts: vec![],
            recommends: vec![],
            download: ModDownload {
                urls: vec!["https://example.invalid/mod.zip".into()],
                filename: "mod.zip".into(),
                size_bytes: 2048,
                sha256: "a".repeat(64),
            },
            install: ModInstall {
                install_type: "archive".into(),
                target_dir: "BepInEx".into(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: vec![],
                preserve_paths: vec![],
            },
            unsupported_strategy: false,
            requires_app_update: false,
        }
    }

    fn installed_mod(
        id: &str,
        name: &str,
        version: &str,
        role: &str,
        enabled: bool,
        status: ModStatus,
    ) -> InstalledMod {
        InstalledMod {
            id: id.into(),
            game_id: "gtfo".into(),
            name: name.into(),
            version: version.into(),
            role: role.into(),
            enabled,
            status,
            requires: vec![],
            conflicts: vec![],
            installed_at: String::new(),
            updated_at: String::new(),
            files: vec![],
        }
    }

    fn sample_model() -> (AppModel, PathBuf) {
        let (engine, dir) = test_engine();
        let mut model = AppModel::new(engine);
        model.selected_game_id = Some("gtfo".into());
        model.catalog = Some(Catalog {
            schema_version: 2,
            catalog_id: "cat".into(),
            catalog_name: "Test".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "gtfo".into(),
                name: "GTFO".into(),
                detect: GameDetect {
                    steam_app_id: Some(493520),
                    steam_folder_name: Some("GTFO".into()),
                    executable: "GTFO.exe".into(),
                },
            }],
            mods: vec![
                catalog_mod(
                    "z-plugin",
                    "Zeta Plugin",
                    "2.0.0",
                    Some("plugin"),
                    "Adds UI tweaks",
                    Some("Alice"),
                    &["hud"],
                ),
                catalog_mod(
                    "a-lib",
                    "AlphaLib",
                    "1.0.0",
                    Some("library"),
                    "Shared helpers",
                    Some("Bob"),
                    &["core"],
                ),
                catalog_mod(
                    "b-fw",
                    "BepInExPack",
                    "5.4.21",
                    Some("framework"),
                    "Loader",
                    Some("BepInEx"),
                    &["loader"],
                ),
                catalog_mod(
                    "m-other",
                    "Beta Mod",
                    "1.2.0",
                    None,
                    "Gameplay tweak",
                    None,
                    &["coop"],
                ),
            ],
        });
        let mut gs = GameState::default();
        gs.mods.insert(
            "z-plugin".into(),
            installed_mod(
                "z-plugin",
                "Zeta Plugin",
                "1.5.0",
                "plugin",
                true,
                ModStatus::Ok,
            ),
        );
        gs.mods.insert(
            "b-fw".into(),
            installed_mod(
                "b-fw",
                "BepInExPack",
                "5.4.21",
                "framework",
                true,
                ModStatus::Drifted,
            ),
        );
        gs.mods.insert(
            "unlisted-x".into(),
            installed_mod(
                "unlisted-x",
                "Old Local Mod",
                "0.9.0",
                "",
                false,
                ModStatus::MissingPayload,
            ),
        );
        model.set_game_state("gtfo".into(), gs);
        (model, dir)
    }

    #[test]
    fn merged_mods_merges_catalog_installed_and_unlisted_with_framework_first_sorting() {
        let (model, dir) = sample_model();
        let merged = model.merged_mods("gtfo");
        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["b-fw", "a-lib", "m-other", "unlisted-x", "z-plugin"]
        );

        assert_eq!(merged[0].status, ModStatus::Drifted);
        assert!(!merged[0].has_update);

        let unlisted = &merged[3];
        assert!(unlisted.unlisted);
        assert_eq!(unlisted.status, ModStatus::MissingPayload);
        assert!(!unlisted.enabled);

        let zeta = &merged[4];
        assert!(zeta.has_update);
        assert_eq!(zeta.installed_version.as_deref(), Some("1.5.0"));
        assert_eq!(zeta.version, "2.0.0");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filtered_mods_respects_filter_and_case_insensitive_search() {
        let (mut model, dir) = sample_model();

        model.filter = ModFilter::Installed;
        let ids: Vec<_> = model
            .filtered_mods("gtfo")
            .iter()
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(ids, vec!["b-fw", "unlisted-x", "z-plugin"]);

        model.filter = ModFilter::Updates;
        let ids: Vec<_> = model
            .filtered_mods("gtfo")
            .iter()
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(ids, vec!["z-plugin"]);

        model.filter = ModFilter::All;
        model.search_query = "ALICE".into();
        assert_eq!(model.filtered_mods("gtfo").len(), 1);
        assert_eq!(model.filtered_mods("gtfo")[0].id, "z-plugin");

        model.search_query = "COOP".into();
        assert_eq!(model.filtered_mods("gtfo")[0].id, "m-other");

        model.search_query = "UNLISTED-X".into();
        assert_eq!(model.filtered_mods("gtfo")[0].id, "unlisted-x");

        model.search_query = "shared helpers".into();
        assert_eq!(model.filtered_mods("gtfo")[0].id, "a-lib");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counts_for_game_computes_all_installed_enabled_and_updates() {
        let (model, dir) = sample_model();
        let counts = model.counts_for_game("gtfo");
        assert_eq!(
            counts,
            GameCounts {
                all: 5,
                installed: 3,
                enabled: 2,
                updates: 1,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ops_model_tracks_progress_stage_cancellation_and_summary() {
        let mut ops = OpsModel::new();
        assert_eq!(ops.active_summary(), (0, None));
        assert!(!ops.cancel_local("missing"));

        let tok_a = ops.begin_op("gtfo".into(), "mod-a".into(), "downloading", "Starting");
        let _tok_b = ops.begin_op("gtfo".into(), "mod-b".into(), "installing", "Unpacking");
        assert!(ops.is_busy("mod-a"));
        assert_eq!(ops.active_summary(), (2, Some(0.0)));

        ops.apply_download_progress(DownloadProgress {
            mod_id: "mod-a".into(),
            bytes_downloaded: 50,
            total_bytes: 100,
            percent: 120.0,
            speed_bytes_per_sec: 1024.0,
            eta_seconds: 1.0,
        });
        assert_eq!(ops.op_for("mod-a").expect("op-a").percent, 100.0);
        assert!(ops.op_for("mod-a").expect("op-a").progress.is_some());

        ops.apply_mod_op(
            "gtfo".into(),
            "mod-b".into(),
            "verifying".into(),
            50.0,
            "Checking".into(),
        );
        assert_eq!(ops.active_summary(), (2, Some(75.0)));

        assert!(ops.cancel_local("mod-a"));
        assert!(tok_a.is_cancelled());

        ops.apply_mod_op(
            "gtfo".into(),
            "mod-a".into(),
            "done".into(),
            100.0,
            "Done".into(),
        );
        assert!(!ops.is_busy("mod-a"));
        assert_eq!(ops.active_summary(), (1, Some(50.0)));

        ops.finish_op("mod-b");
        ops.finish_op("mod-a");
        assert_eq!(ops.active_summary(), (0, None));
    }

    #[test]
    fn ops_model_clears_transitive_deps_on_root_finish_and_ignores_late_events() {
        let mut ops = OpsModel::new();
        let _tok = ops.begin_op("gtfo".into(), "root-mod".into(), "installing", "Starting");

        // Transitive dependency emits download progress and stage updates without its own root op.
        ops.apply_download_progress(DownloadProgress {
            mod_id: "dep-lib".into(),
            bytes_downloaded: 25,
            total_bytes: 100,
            percent: 25.0,
            speed_bytes_per_sec: 100.0,
            eta_seconds: 1.0,
        });
        ops.apply_mod_op(
            "gtfo".into(),
            "dep-fw".into(),
            "extracting".into(),
            60.0,
            "Unpacking".into(),
        );
        assert!(ops.is_busy("dep-lib"));
        assert!(ops.is_busy("dep-fw"));

        // Finishing the root clears all transitive deps for that game (even if dep "done" lagged).
        ops.finish_op("root-mod");
        assert!(!ops.is_busy("root-mod"));
        assert!(!ops.is_busy("dep-lib"));
        assert!(!ops.is_busy("dep-fw"));
        assert_eq!(ops.active_summary(), (0, None));

        // Late non-terminal events after finish must not re-insert zombie ops.
        ops.apply_download_progress(DownloadProgress {
            mod_id: "dep-lib".into(),
            bytes_downloaded: 90,
            total_bytes: 100,
            percent: 90.0,
            speed_bytes_per_sec: 100.0,
            eta_seconds: 0.1,
        });
        ops.apply_mod_op(
            "gtfo".into(),
            "root-mod".into(),
            "verifying".into(),
            80.0,
            "Late event".into(),
        );
        assert_eq!(ops.active_summary(), (0, None));
        assert!(!ops.is_busy("dep-lib"));
        assert!(!ops.is_busy("root-mod"));
    }

    #[test]
    fn ops_model_tracks_update_all_game_op_lifecycle_and_clamps_nan() {
        let mut ops = OpsModel::new();
        ops.begin_game_op("gtfo");

        ops.apply_mod_op(
            "gtfo".into(),
            "mod-1".into(),
            "updating".into(),
            f64::NAN,
            "Starting".into(),
        );
        assert_eq!(ops.op_for("mod-1").expect("mod-1").percent, 0.0);

        ops.apply_download_progress(DownloadProgress {
            mod_id: "mod-2".into(),
            bytes_downloaded: 0,
            total_bytes: 0,
            percent: f64::NAN,
            speed_bytes_per_sec: 0.0,
            eta_seconds: 0.0,
        });
        assert_eq!(ops.op_for("mod-2").expect("mod-2").percent, 0.0);
        assert_eq!(ops.active_summary(), (2, Some(0.0)));

        // Different game without an active root op is ignored.
        ops.apply_mod_op(
            "other-game".into(),
            "mod-x".into(),
            "updating".into(),
            50.0,
            "Ignored".into(),
        );
        assert!(!ops.is_busy("mod-x"));

        ops.finish_game_op("gtfo");
        assert_eq!(ops.active_summary(), (0, None));
        assert!(!ops.is_busy("mod-1"));
        assert!(!ops.is_busy("mod-2"));
    }

    #[test]
    fn ops_model_op_for_game_scopes_to_game_id_or_empty() {
        let mut ops = OpsModel::new();
        let _tok = ops.begin_op("gtfo".into(), "shared-mod".into(), "installing", "Working");
        assert!(ops.op_for_game("gtfo", "shared-mod").is_some());
        assert!(ops.op_for_game("ror2", "shared-mod").is_none());

        // When multiple games have active ops, an unmatched download progress event has empty game_id.
        ops.begin_game_op("ror2");
        ops.apply_download_progress(DownloadProgress {
            mod_id: "ambiguous-dep".into(),
            bytes_downloaded: 10,
            total_bytes: 100,
            percent: 10.0,
            speed_bytes_per_sec: 10.0,
            eta_seconds: 9.0,
        });
        assert_eq!(
            ops.op_for("ambiguous-dep").expect("ambiguous-dep").game_id,
            ""
        );
        assert!(ops.op_for_game("gtfo", "ambiguous-dep").is_some());
        assert!(ops.op_for_game("ror2", "ambiguous-dep").is_some());

        ops.finish_op("shared-mod");
        ops.finish_game_op("ror2");
    }

    #[test]
    fn formatting_helpers_produce_expected_strings() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024 / 2), "1.50 GB");

        assert_eq!(format_speed(0.0), "—");
        assert_eq!(format_speed(2048.0), "2.0 KB/s");

        assert_eq!(format_eta(-1.0), "—");
        assert_eq!(format_eta(42.0), "42s");
        assert_eq!(format_eta(125.0), "2m 05s");
        assert_eq!(format_eta(3665.0), "1h 01m");

        assert_eq!(format_version(""), "—");
        assert_eq!(format_version("1.2.3"), "v1.2.3");
        assert_eq!(format_version("v2.0.0"), "v2.0.0");

        assert_eq!(format_stage("downloading"), "Downloading");
        assert_eq!(format_stage("extracting"), "Extracting");
        assert_eq!(format_stage("done"), "Done");
        assert_eq!(format_stage(""), "Working");

        let short = Path::new(r"D:\Games\GTFO");
        assert_eq!(compact_path(short), r"D:\Games\GTFO");
        let long = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Risk of Rain 2");
        let compacted = compact_path(long);
        assert!(compacted.contains("..."));
        assert!(compacted.ends_with(r"common\Risk of Rain 2"));
    }

    #[test]
    fn startup_view_defaults_to_home_and_stays_home_after_catalog_refresh() {
        let (engine, dir) = test_engine();
        let mut model = AppModel::new(engine);
        assert_eq!(model.active_view, WorkspaceView::Home);

        let cat1 = Catalog {
            schema_version: 2,
            catalog_id: "cat".into(),
            catalog_name: "Cat 1".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "gtfo".into(),
                name: "GTFO".into(),
                detect: GameDetect {
                    steam_app_id: Some(493520),
                    steam_folder_name: Some("GTFO".into()),
                    executable: "GTFO.exe".into(),
                },
            }],
            mods: vec![],
        };
        model.apply_catalog(cat1.clone());
        assert_eq!(model.active_view, WorkspaceView::Home);
        assert_eq!(model.selected_game_id.as_deref(), Some("gtfo"));

        let mut cat2 = cat1;
        cat2.catalog_name = "Cat 2".into();
        model.apply_catalog(cat2);
        assert_eq!(model.active_view, WorkspaceView::Home);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ops_model_has_active_game_op_guards_play() {
        let (mut model, dir) = sample_model();
        let mut ops = OpsModel::new();

        assert!(!ops.has_active_game_op("gtfo"));
        assert!(!model.can_play_game("gtfo", &ops));

        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
                detected: None,
                override_verified: true,
            },
        );
        assert!(model.can_play_game("gtfo", &ops));

        let _tok = ops.begin_op("gtfo".into(), "mod-a".into(), "installing", "Working");
        assert!(ops.has_active_game_op("gtfo"));
        assert!(!model.can_play_game("gtfo", &ops));
        ops.finish_op("mod-a");
        assert!(!ops.has_active_game_op("gtfo"));
        assert!(model.can_play_game("gtfo", &ops));

        ops.begin_game_op("gtfo");
        assert!(ops.has_active_game_op("gtfo"));
        assert!(!model.can_play_game("gtfo", &ops));
        ops.finish_game_op("gtfo");
        assert!(model.can_play_game("gtfo", &ops));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_game_resets_search_query_and_filter_to_all() {
        let (mut model, dir) = sample_model();
        model.search_query = "zeta".into();
        model.filter = ModFilter::Installed;
        model.selected_mod_id = Some("z-plugin".into());
        model.inspector_open = true;

        let changed = model.select_game("ror2", ModFilter::All);
        assert!(changed);
        assert_eq!(model.active_view, WorkspaceView::Game);
        assert_eq!(model.selected_game_id.as_deref(), Some("ror2"));
        assert_eq!(model.filter, ModFilter::All);
        assert!(model.search_query.is_empty());
        assert!(model.selected_mod_id.is_none());
        assert!(!model.inspector_open);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_game_with_updates_filter_lands_on_updates() {
        let (mut model, dir) = sample_model();
        model.search_query = "stale".into();
        model.filter = ModFilter::Installed;

        let changed = model.select_game("gtfo", ModFilter::Updates);
        assert!(!changed);
        assert_eq!(model.active_view, WorkspaceView::Game);
        assert_eq!(model.filter, ModFilter::Updates);
        assert!(model.search_query.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn can_play_game_returns_false_while_launching_and_recovers_on_finish() {
        let (mut model, dir) = sample_model();
        let mut ops = OpsModel::new();
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
                detected: None,
                override_verified: true,
            },
        );
        assert!(model.can_play_game("gtfo", &ops));
        assert!(!ops.is_launching("gtfo"));

        ops.start_launching("gtfo");
        assert!(ops.is_launching("gtfo"));
        assert!(!model.can_play_game("gtfo", &ops));

        ops.finish_launching("gtfo");
        assert!(!ops.is_launching("gtfo"));
        assert!(model.can_play_game("gtfo", &ops));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ops_model_is_game_locked_covers_ops_update_all_and_launch() {
        let mut ops = OpsModel::new();
        assert!(!ops.is_game_locked("gtfo"));
        assert!(!ops.is_game_locked("ror2"));

        let _tok = ops.begin_op("gtfo".into(), "m1".into(), "downloading", "Working");
        assert!(ops.is_game_locked("gtfo"));
        assert!(!ops.is_game_locked("ror2"));
        ops.finish_op("m1");
        assert!(!ops.is_game_locked("gtfo"));

        ops.begin_game_op("gtfo");
        assert!(ops.is_game_locked("gtfo"));
        assert!(!ops.is_game_locked("ror2"));
        ops.finish_game_op("gtfo");
        assert!(!ops.is_game_locked("gtfo"));

        let _ua = ops.begin_update_all("gtfo");
        assert!(ops.is_game_locked("gtfo"));
        assert!(!ops.is_game_locked("ror2"));
        ops.finish_update_all("gtfo");
        assert!(!ops.is_game_locked("gtfo"));

        ops.start_launching("gtfo");
        assert!(ops.is_game_locked("gtfo"));
        assert!(!ops.is_game_locked("ror2"));
        ops.finish_launching("gtfo");
        assert!(!ops.is_game_locked("gtfo"));
    }

    #[test]
    fn ops_model_update_all_cancel_state_is_game_scoped() {
        let mut ops = OpsModel::new();
        let tok = ops.begin_update_all("gtfo");
        assert!(ops.is_updating_all("gtfo"));
        assert!(!ops.is_updating_all("ror2"));
        assert!(!ops.is_cancelling_update_all("gtfo"));
        assert!(!ops.cancel_update_all("ror2"));

        assert!(ops.cancel_update_all("gtfo"));
        assert!(tok.is_cancelled());
        assert!(ops.is_cancelling_update_all("gtfo"));
        assert!(!ops.is_cancelling_update_all("ror2"));

        ops.finish_update_all("gtfo");
        assert!(!ops.is_updating_all("gtfo"));
        assert!(!ops.is_cancelling_update_all("gtfo"));
        assert!(!ops.is_game_locked("gtfo"));
    }

    #[test]
    fn app_model_clear_verify_results_for_game_only_clears_target_game() {
        let (mut model, dir) = sample_model();
        let ok_res = VerifyResult {
            ok: true,
            missing: vec![],
            corrupted: vec![],
            modified_configs: vec![],
            missing_payload: false,
        };
        model
            .verify_results
            .insert(AppModel::verify_result_key("gtfo", "m1"), ok_res.clone());
        model
            .verify_results
            .insert(AppModel::verify_result_key("gtfo", "m2"), ok_res.clone());
        model
            .verify_results
            .insert(AppModel::verify_result_key("ror2", "m1"), ok_res);

        assert!(model.clear_verify_results_for_game("gtfo"));
        assert!(model.verify_result("gtfo", "m1").is_none());
        assert!(model.verify_result("gtfo", "m2").is_none());
        assert!(model.verify_result("ror2", "m1").is_some());
        assert!(!model.clear_verify_results_for_game("gtfo"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vanilla_snapshot_count_tracks_installed_snapshot_entries() {
        let (mut model, dir) = sample_model();
        assert_eq!(model.vanilla_snapshot_count("gtfo"), 0);

        let gs = model.game_state_mut("gtfo").expect("gtfo state");
        for m in gs.mods.values_mut() {
            m.enabled = false;
        }
        gs.vanilla_snapshot = vec![
            "z-plugin".into(),
            "z-plugin".into(),
            "b-fw".into(),
            "uninstalled-ghost".into(),
        ];
        assert_eq!(model.vanilla_snapshot_count("gtfo"), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slash_shortcut_only_triggers_in_game_view_and_not_in_modal() {
        let (model, dir) = sample_model();
        let games = model.games();

        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Game,
                false,
                false,
                games,
                Some("gtfo"),
                false,
            ),
            Some(GlobalShortcutAction::FocusSearch)
        );
        // No-op on Home or Settings.
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Home,
                false,
                false,
                games,
                Some("gtfo"),
                false,
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Settings,
                false,
                false,
                games,
                Some("gtfo"),
                false,
            ),
            None
        );
        // No-op when search input focused or dialog open.
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Game,
                true,
                false,
                games,
                Some("gtfo"),
                false,
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Game,
                false,
                true,
                games,
                Some("gtfo"),
                false,
            ),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_menu_blocks_global_shortcuts_and_mod_row_keys() {
        let (model, dir) = sample_model();
        let games = model.games();
        let menu_blocking = true;

        for input in [
            GlobalShortcutInput::SlashSearch,
            GlobalShortcutInput::CtrlZero,
            GlobalShortcutInput::CtrlDigit(1),
            GlobalShortcutInput::PlayGame,
        ] {
            assert_eq!(
                resolve_global_shortcut(
                    input,
                    WorkspaceView::Game,
                    false,
                    menu_blocking,
                    games,
                    Some("gtfo"),
                    true,
                ),
                None
            );
        }

        assert!(mod_row_keys_blocked(menu_blocking, false, false));
        let visible = vec!["mod-a".to_string(), "mod-b".to_string()];
        for input in [
            ModRowKeyInput::Up,
            ModRowKeyInput::Down,
            ModRowKeyInput::Space,
            ModRowKeyInput::Enter,
        ] {
            assert_eq!(
                resolve_mod_row_key(
                    input,
                    WorkspaceView::Game,
                    false,
                    mod_row_keys_blocked(menu_blocking, false, false),
                    true,
                    &visible,
                    Some("mod-a"),
                ),
                None
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ctrl_0_opens_home_and_ctrl_digits_ignore_out_of_range() {
        let (model, dir) = sample_model();
        let games = model.games(); // 1 game: "gtfo"

        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::CtrlZero,
                WorkspaceView::Game,
                false,
                false,
                games,
                Some("gtfo"),
                false,
            ),
            Some(GlobalShortcutAction::OpenHome)
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::CtrlZero,
                WorkspaceView::Game,
                false,
                true,
                games,
                Some("gtfo"),
                false,
            ),
            None
        );

        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::CtrlDigit(1),
                WorkspaceView::Home,
                false,
                false,
                games,
                None,
                false,
            ),
            Some(GlobalShortcutAction::SelectGame("gtfo".into()))
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::CtrlDigit(2),
                WorkspaceView::Home,
                false,
                false,
                games,
                None,
                false,
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::CtrlDigit(0),
                WorkspaceView::Home,
                false,
                false,
                games,
                None,
                false,
            ),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn f5_only_plays_in_game_view_when_can_play_game() {
        let (mut model, dir) = sample_model();
        let mut ops = OpsModel::new();
        let games = model.games().to_vec();

        // Unverified folder -> can_play_game is false -> F5 no-op.
        assert!(!model.can_play_game("gtfo", &ops));
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                false,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            None
        );

        // Verified folder -> plays in Game view, ignored on Home/Settings or in modal.
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
                detected: None,
                override_verified: true,
            },
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                false,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            Some(GlobalShortcutAction::PlayGame("gtfo".into()))
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Home,
                false,
                false,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Settings,
                false,
                false,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                true,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            None
        );

        // Launch cooldown -> can_play_game is false -> F5 no-op.
        ops.start_launching("gtfo");
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                false,
                &games,
                Some("gtfo"),
                model.can_play_game("gtfo", &ops),
            ),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn minimized_window_keeps_last_valid_bounds() {
        let valid = rainstaller_core::WindowBounds {
            x: 100.0,
            y: 80.0,
            width: 1160.0,
            height: 760.0,
            maximized: false,
        };
        let minimized_bogus = rainstaller_core::WindowBounds {
            x: -32000.0,
            y: -32000.0,
            width: 160.0,
            height: 28.0,
            maximized: false,
        };
        assert_eq!(
            next_persisted_window_bounds(Some(valid), minimized_bogus, true),
            Some(valid)
        );
        assert_eq!(
            next_persisted_window_bounds(None, minimized_bogus, true),
            None
        );

        let resized = rainstaller_core::WindowBounds {
            x: 150.0,
            y: 90.0,
            width: 1280.0,
            height: 820.0,
            maximized: true,
        };
        assert_eq!(
            next_persisted_window_bounds(Some(valid), resized, false),
            Some(resized)
        );
    }

    #[test]
    fn step_focused_mod_starts_at_first_or_last_and_clamps_bounds() {
        let ids: Vec<String> = vec!["a".into(), "b".into(), "c".into()];

        // Empty list returns None.
        assert_eq!(step_focused_mod(&[], None, 1), None);
        assert_eq!(step_focused_mod(&[], Some("a"), -1), None);

        // From None: Down starts at first, Up starts at last.
        assert_eq!(step_focused_mod(&ids, None, 1).as_deref(), Some("a"));
        assert_eq!(step_focused_mod(&ids, None, -1).as_deref(), Some("c"));

        // Stepping forward and clamping at bottom.
        assert_eq!(step_focused_mod(&ids, Some("a"), 1).as_deref(), Some("b"));
        assert_eq!(step_focused_mod(&ids, Some("c"), 1).as_deref(), Some("c"));

        // Stepping backward and clamping at top.
        assert_eq!(step_focused_mod(&ids, Some("b"), -1).as_deref(), Some("a"));
        assert_eq!(step_focused_mod(&ids, Some("a"), -1).as_deref(), Some("a"));

        // Stale id not in visible list resets cleanly to first/last.
        assert_eq!(
            step_focused_mod(&ids, Some("gone"), 1).as_deref(),
            Some("a")
        );
        assert_eq!(
            step_focused_mod(&ids, Some("gone"), -1).as_deref(),
            Some("c")
        );
    }

    #[test]
    fn sync_focused_mod_clears_when_visible_list_empty_or_mod_filtered_out() {
        let ids: Vec<String> = vec!["a".into(), "b".into()];

        assert_eq!(sync_focused_mod(&ids, Some("b")).as_deref(), Some("b"));
        assert_eq!(sync_focused_mod(&ids, Some("c")), None);
        assert_eq!(sync_focused_mod(&[], Some("a")), None);
        assert_eq!(sync_focused_mod(&ids, None), None);
    }

    #[test]
    fn filter_search_and_game_switch_reset_or_clamp_focused_mod() {
        let (mut model, dir) = sample_model();
        model.active_view = WorkspaceView::Game;
        model.focused_mod_id = Some("m-other".into());
        model.keyboard_nav_active = true;

        // Visible in All filter -> preserved.
        model.sync_focused_mod_for_active_game();
        assert_eq!(model.focused_mod_id.as_deref(), Some("m-other"));
        assert!(model.keyboard_nav_active);

        // Switching to Installed filters out m-other -> cleared.
        model.filter = ModFilter::Installed;
        model.sync_focused_mod_for_active_game();
        assert_eq!(model.focused_mod_id, None);
        assert!(!model.keyboard_nav_active);

        // Searching narrows to z-plugin -> preserved while matching, cleared when non-matching.
        model.filter = ModFilter::All;
        model.focused_mod_id = Some("z-plugin".into());
        model.keyboard_nav_active = true;
        model.search_query = "zeta".into();
        model.sync_focused_mod_for_active_game();
        assert_eq!(model.focused_mod_id.as_deref(), Some("z-plugin"));

        model.search_query = "no-such-mod".into();
        model.sync_focused_mod_for_active_game();
        assert_eq!(model.focused_mod_id, None);
        assert!(!model.keyboard_nav_active);

        // Switching games clears focused_mod_id and keyboard_nav_active.
        model.search_query.clear();
        model.focused_mod_id = Some("b-fw".into());
        model.keyboard_nav_active = true;
        model.select_game("ror2", ModFilter::All);
        assert_eq!(model.focused_mod_id, None);
        assert!(!model.keyboard_nav_active);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn row_key_action_ignored_when_search_focused_or_dialog_open() {
        let visible: Vec<String> = vec!["b-fw".into(), "a-lib".into(), "z-plugin".into()];

        for key in [
            ModRowKeyInput::Up,
            ModRowKeyInput::Down,
            ModRowKeyInput::Space,
            ModRowKeyInput::Enter,
        ] {
            // Search/text input focused -> ignored.
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Game,
                    true,
                    false,
                    true,
                    &visible,
                    Some("b-fw")
                ),
                None
            );
            // Dialog open -> ignored.
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Game,
                    false,
                    true,
                    true,
                    &visible,
                    Some("b-fw")
                ),
                None
            );
            // Non-game views -> ignored.
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Home,
                    false,
                    false,
                    true,
                    &visible,
                    Some("b-fw")
                ),
                None
            );
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Settings,
                    false,
                    false,
                    true,
                    &visible,
                    Some("b-fw")
                ),
                None
            );
        }

        // Space/Enter ignored when keyboard focus ring is not visible (e.g. after pointer click).
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Space,
                WorkspaceView::Game,
                false,
                false,
                false,
                &visible,
                Some("a-lib"),
            ),
            None
        );
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Enter,
                WorkspaceView::Game,
                false,
                false,
                false,
                &visible,
                Some("a-lib"),
            ),
            None
        );

        // Active in Game view when unlocked.
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Down,
                WorkspaceView::Game,
                false,
                false,
                false,
                &visible,
                Some("b-fw"),
            ),
            Some(ModRowKeyAction::MoveFocus {
                mod_id: "a-lib".into(),
                index: 1,
            })
        );
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Space,
                WorkspaceView::Game,
                false,
                false,
                true,
                &visible,
                Some("a-lib"),
            ),
            Some(ModRowKeyAction::ToggleOrInstall("a-lib".into()))
        );
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Enter,
                WorkspaceView::Game,
                false,
                false,
                true,
                &visible,
                Some("a-lib"),
            ),
            Some(ModRowKeyAction::Inspect("a-lib".into()))
        );
    }

    #[test]
    fn dismissed_version_hides_only_matching_version_and_resurfaces_on_newer_release() {
        assert_eq!(normalize_version_tag("v0.1.5"), "0.1.5");
        assert_eq!(normalize_version_tag("  V0.1.5  "), "0.1.5");
        assert_eq!(normalize_version_tag("0.1.5"), "0.1.5");
        assert_eq!(normalize_version_tag("vv0.1.5"), "0.1.5");
        assert_eq!(normalize_version_tag("   "), "");

        assert!(!is_update_dismissed(None, "v0.1.5"));
        assert!(!is_update_dismissed(Some(""), "v0.1.5"));
        assert!(is_update_dismissed(Some("0.1.5"), "v0.1.5"));
        assert!(is_update_dismissed(Some("v0.1.5"), "0.1.5"));
        assert!(!is_update_dismissed(Some("v0.1.5"), "v0.1.6"));

        let info_015 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            ..Default::default()
        };
        let info_016 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "0.1.6".into(),
            has_update: true,
            ..Default::default()
        };
        let info_no_update = UpdateInfo {
            current_version: "0.1.5".into(),
            latest_version: "0.1.5".into(),
            has_update: false,
            ..Default::default()
        };
        let pending_015 = rainstaller_core::PendingUpdate {
            version: "0.1.5".into(),
            sha256: "a".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };
        let pending_016 = rainstaller_core::PendingUpdate {
            version: "v0.1.6".into(),
            ..pending_015.clone()
        };

        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Available(info_015.clone()),
            None
        ));
        assert!(!should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Available(info_no_update),
            None
        ));
        assert!(!should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Available(info_015.clone()),
            Some("0.1.5")
        ));
        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Available(info_016.clone()),
            Some("0.1.5")
        ));

        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Downloading {
                info: info_015.clone(),
                downloaded: 10,
                total: Some(100),
            },
            None
        ));
        assert!(!should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Downloading {
                info: info_015,
                downloaded: 10,
                total: Some(100),
            },
            Some("v0.1.5")
        ));
        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Downloading {
                info: info_016,
                downloaded: 10,
                total: Some(100),
            },
            Some("v0.1.5")
        ));

        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Ready(pending_015.clone()),
            None
        ));
        assert!(!should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Ready(pending_015),
            Some("v0.1.5")
        ));
        assert!(should_show_update_pill(
            &rainstaller_core::AppUpdateStatus::Ready(pending_016),
            Some("v0.1.5")
        ));

        for hidden in [
            rainstaller_core::AppUpdateStatus::Idle,
            rainstaller_core::AppUpdateStatus::Checking,
            rainstaller_core::AppUpdateStatus::UpToDate { checked_at: None },
            rainstaller_core::AppUpdateStatus::Installing,
            rainstaller_core::AppUpdateStatus::Failed {
                message: "boom".into(),
                retryable_info: None,
            },
        ] {
            assert!(!should_show_update_pill(&hidden, None));
        }
    }

    #[test]
    fn update_dialog_counts_as_open_dialog_blocking_mod_row_shortcuts() {
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-update-dlg-test-{}",
            std::process::id()
        ));
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut model = AppModel::new(engine);
        let visible = vec!["m1".to_string(), "m2".to_string()];

        assert!(!model.is_dialog_open());
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Space,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                true,
                &visible,
                Some("m1"),
            ),
            Some(ModRowKeyAction::ToggleOrInstall("m1".into()))
        );

        model.update_dialog = Some(UpdateDialogMode::Update);
        assert!(model.is_dialog_open());
        for key in [
            ModRowKeyInput::Up,
            ModRowKeyInput::Down,
            ModRowKeyInput::Space,
            ModRowKeyInput::Enter,
        ] {
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Game,
                    false,
                    model.is_dialog_open(),
                    true,
                    &visible,
                    Some("m1"),
                ),
                None
            );
        }
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                &[],
                Some("g1"),
                true,
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                &[],
                Some("g1"),
                true,
            ),
            None
        );

        model.update_dialog = Some(UpdateDialogMode::WhatsNew {
            applied: rainstaller_core::AppliedUpdate {
                version: "0.1.5".into(),
                notes: "Hello".into(),
                published_at: None,
            },
            just_updated: true,
        });
        assert!(model.is_dialog_open());

        model.update_dialog = None;
        assert!(!model.is_dialog_open());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn should_announce_update_fires_once_on_ready_when_auto_download_and_on_available_when_manual()
    {
        let info = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            ..Default::default()
        };
        let info_no_update = UpdateInfo {
            current_version: "0.1.5".into(),
            latest_version: "0.1.5".into(),
            has_update: false,
            ..Default::default()
        };
        let pending = rainstaller_core::PendingUpdate {
            version: "0.1.5".into(),
            sha256: "a".repeat(64),
            size_bytes: 2048,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: "Notes".into(),
            published_at: None,
            release_url: String::new(),
        };

        // auto_download == true: only Ready announces, not Available or Downloading
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Available(info.clone()), true, None, None),
            None
        );
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Downloading {
                    info: info.clone(),
                    downloaded: 50,
                    total: Some(100),
                },
                true,
                None,
                None,
            ),
            None
        );
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Ready(pending.clone()), true, None, None),
            Some("0.1.5".to_string())
        );
        // Already announced -> None
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Ready(pending.clone()),
                true,
                None,
                Some("v0.1.5"),
            ),
            None
        );

        // auto_download == false: Available (with has_update) and Ready announce once
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Available(info.clone()), false, None, None),
            Some("0.1.5".to_string())
        );
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Available(info_no_update),
                false,
                None,
                None
            ),
            None
        );
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Available(info.clone()),
                false,
                None,
                Some("0.1.5"),
            ),
            None
        );
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Ready(pending.clone()), false, None, None),
            Some("0.1.5".to_string())
        );
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Ready(pending), false, None, Some("0.1.5"),),
            None
        );
        assert_eq!(
            should_announce_update(&AppUpdateStatus::Idle, false, None, None),
            None
        );
    }

    #[test]
    fn should_announce_update_respects_dismissed_and_resets_for_newer_version() {
        let info_015 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            ..Default::default()
        };
        let info_016 = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.6".into(),
            has_update: true,
            ..Default::default()
        };
        let pending_015 = rainstaller_core::PendingUpdate {
            version: "0.1.5".into(),
            sha256: "b".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };
        let pending_016 = rainstaller_core::PendingUpdate {
            version: "v0.1.6".into(),
            ..pending_015.clone()
        };

        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Ready(pending_015.clone()),
                true,
                Some("v0.1.5"),
                None,
            ),
            None
        );
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Available(info_015),
                false,
                Some("0.1.5"),
                None,
            ),
            None
        );
        // Newer version resurfaces even when 0.1.5 was both dismissed and announced.
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Ready(pending_016),
                true,
                Some("0.1.5"),
                Some("0.1.5"),
            ),
            Some("0.1.6".to_string())
        );
        assert_eq!(
            should_announce_update(
                &AppUpdateStatus::Available(info_016),
                false,
                Some("0.1.5"),
                Some("v0.1.5"),
            ),
            Some("0.1.6".to_string())
        );
    }

    #[test]
    fn updated_flag_resolution_opens_whats_new_or_toast_and_ignores_mismatch() {
        let applied = AppliedUpdate {
            version: "v0.1.5".into(),
            notes: "### What's New\n- Cool stuff".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
        };

        // Flag off -> never opens even if applied matches
        assert_eq!(
            resolve_updated_launch(false, Some(applied.clone()), "0.1.5", true),
            UpdatedLaunchOutcome::None
        );
        // Missing applied -> None
        assert_eq!(
            resolve_updated_launch(true, None, "0.1.5", true),
            UpdatedLaunchOutcome::None
        );
        // Stale / mismatched version -> None (never shows stale notes)
        assert_eq!(
            resolve_updated_launch(true, Some(applied.clone()), "0.1.6", true),
            UpdatedLaunchOutcome::None
        );
        assert_eq!(
            resolve_updated_launch(true, Some(applied.clone()), "0.1.6", false),
            UpdatedLaunchOutcome::None
        );
        // Matching version + show_whats_new = true -> OpenWhatsNew
        assert_eq!(
            resolve_updated_launch(true, Some(applied.clone()), "0.1.5", true),
            UpdatedLaunchOutcome::OpenWhatsNew(applied.clone())
        );
        // Matching version + show_whats_new = false -> ShowToast
        assert_eq!(
            resolve_updated_launch(true, Some(applied), "0.1.5", false),
            UpdatedLaunchOutcome::ShowToast("Updated to Rainstaller v0.1.5".into())
        );
    }

    #[test]
    fn should_apply_incoming_update_status_guards_active_transfer_install_and_ready() {
        let info = UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: "v0.1.5".into(),
            has_update: true,
            exe_url: "https://example.invalid/Rainstaller.exe".into(),
            sha256_url: "https://example.invalid/Rainstaller.exe.sha256".into(),
            ..Default::default()
        };
        let pending = rainstaller_core::PendingUpdate {
            version: "v0.1.5".into(),
            sha256: "a".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.1.5.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };
        let downloading = AppUpdateStatus::Downloading {
            info: info.clone(),
            downloaded: 256,
            total: Some(1024),
        };
        let ready = AppUpdateStatus::Ready(pending);
        let available = AppUpdateStatus::Available(info.clone());
        let up_to_date = AppUpdateStatus::UpToDate { checked_at: None };
        let non_retry_failed = AppUpdateStatus::Failed {
            message: "network".into(),
            retryable_info: None,
        };
        let retry_failed = AppUpdateStatus::Failed {
            message: "download".into(),
            retryable_info: Some(info),
        };

        // Downloading blocks overlapping check statuses and non-retryable check failures.
        for blocked in [
            &AppUpdateStatus::Idle,
            &AppUpdateStatus::Checking,
            &up_to_date,
            &available,
            &non_retry_failed,
        ] {
            assert!(!should_apply_incoming_update_status(&downloading, blocked));
        }
        for allowed in [
            &downloading,
            &ready,
            &AppUpdateStatus::Installing,
            &retry_failed,
        ] {
            assert!(should_apply_incoming_update_status(&downloading, allowed));
        }

        // Installing blocks all non-install/non-failure updates.
        for blocked in [
            &AppUpdateStatus::Idle,
            &AppUpdateStatus::Checking,
            &up_to_date,
            &available,
            &downloading,
            &ready,
        ] {
            assert!(!should_apply_incoming_update_status(
                &AppUpdateStatus::Installing,
                blocked
            ));
        }
        assert!(should_apply_incoming_update_status(
            &AppUpdateStatus::Installing,
            &non_retry_failed
        ));
        assert!(should_apply_incoming_update_status(
            &AppUpdateStatus::Installing,
            &retry_failed
        ));

        // Ready blocks non-retryable check failures but permits newer Available or Installing.
        assert!(!should_apply_incoming_update_status(
            &ready,
            &non_retry_failed
        ));
        assert!(should_apply_incoming_update_status(&ready, &available));
        assert!(should_apply_incoming_update_status(
            &ready,
            &AppUpdateStatus::Installing
        ));

        // Normal idle/checking states accept incoming statuses.
        assert!(should_apply_incoming_update_status(
            &AppUpdateStatus::Idle,
            &available
        ));
        assert!(should_apply_incoming_update_status(
            &AppUpdateStatus::Checking,
            &non_retry_failed
        ));
    }

    #[test]
    fn copy_loadout_toast_message_formats_singular_plural_and_skipped() {
        let single = ExportLoadoutResult {
            code: "RAIN1-test".into(),
            game_id: "gtfo".into(),
            included_count: 1,
            skipped_unlisted: 0,
        };
        assert_eq!(
            copy_loadout_toast_message("GTFO", &single),
            "Copied GTFO loadout (1 mod)"
        );

        let multi = ExportLoadoutResult {
            included_count: 4,
            ..single.clone()
        };
        assert_eq!(
            copy_loadout_toast_message("GTFO", &multi),
            "Copied GTFO loadout (4 mods)"
        );

        let skipped = ExportLoadoutResult {
            included_count: 3,
            skipped_unlisted: 2,
            ..single
        };
        assert_eq!(
            copy_loadout_toast_message("GTFO", &skipped),
            "Copied GTFO loadout (3 mods; 2 unlisted skipped)"
        );
    }

    #[test]
    fn enabled_catalog_mod_count_skips_disabled_and_unlisted_mods() {
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-enabled-cat-count-{}",
            std::process::id()
        ));
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut model = AppModel::new(engine);

        assert_eq!(model.enabled_catalog_mod_count("gtfo"), 0);

        let mk_mod = |id: &str, game_id: &str| rainstaller_core::Mod {
            id: id.into(),
            game_id: game_id.into(),
            name: id.into(),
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
            download: rainstaller_core::ModDownload {
                urls: vec!["https://example.invalid/m.zip".into()],
                filename: "m.zip".into(),
                size_bytes: 100,
                sha256: "a".repeat(64),
            },
            install: rainstaller_core::ModInstall {
                install_type: "archive".into(),
                target_dir: "BepInEx".into(),
                target_name: None,
                archive_root: None,
                strip_components: 0,
                exclude: vec![],
                preserve_paths: vec![],
            },
            unsupported_strategy: false,
            requires_app_update: false,
        };
        model.apply_catalog(Catalog {
            schema_version: 2,
            catalog_id: "c".into(),
            catalog_name: "C".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "gtfo".into(),
                name: "GTFO".into(),
                detect: rainstaller_core::GameDetect {
                    steam_app_id: Some(493520),
                    steam_folder_name: Some("GTFO".into()),
                    executable: "GTFO.exe".into(),
                },
            }],
            mods: vec![
                mk_mod("m1", "gtfo"),
                mk_mod("m2", "gtfo"),
                mk_mod("other", "ror2"),
            ],
        });

        let mk_inst = |id: &str, enabled: bool| InstalledMod {
            id: id.into(),
            game_id: "gtfo".into(),
            name: id.into(),
            version: "1.0.0".into(),
            role: "plugin".into(),
            enabled,
            status: ModStatus::Ok,
            requires: vec![],
            conflicts: vec![],
            installed_at: String::new(),
            updated_at: String::new(),
            files: vec![],
        };
        let mut gs = GameState::default();
        gs.mods.insert("m1".into(), mk_inst("m1", true));
        gs.mods.insert("m2".into(), mk_inst("m2", false));
        gs.mods.insert("unlisted".into(), mk_inst("unlisted", true));
        gs.mods.insert("other".into(), mk_inst("other", true));
        model.set_game_state("gtfo".into(), gs);

        assert_eq!(model.enabled_catalog_mod_count("gtfo"), 1);
        assert_eq!(model.enabled_catalog_mod_count("ror2"), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_loadout_dialog_counts_as_open_dialog_blocking_mod_row_shortcuts() {
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-import-loadout-dlg-test-{}",
            std::process::id()
        ));
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut model = AppModel::new(engine);
        let visible = vec!["m1".to_string(), "m2".to_string()];

        assert!(!model.is_dialog_open());
        model.import_loadout_dialog = Some(ImportLoadoutState::default());
        assert!(model.is_dialog_open());

        for key in [
            ModRowKeyInput::Up,
            ModRowKeyInput::Down,
            ModRowKeyInput::Space,
            ModRowKeyInput::Enter,
        ] {
            assert_eq!(
                resolve_mod_row_key(
                    key,
                    WorkspaceView::Game,
                    false,
                    model.is_dialog_open(),
                    true,
                    &visible,
                    Some("m1"),
                ),
                None
            );
        }
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::SlashSearch,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                &[],
                Some("g1"),
                true,
            ),
            None
        );
        assert_eq!(
            resolve_global_shortcut(
                GlobalShortcutInput::PlayGame,
                WorkspaceView::Game,
                false,
                model.is_dialog_open(),
                &[],
                Some("g1"),
                true,
            ),
            None
        );

        model.import_loadout_dialog = None;
        assert!(!model.is_dialog_open());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mod_row_keys_blocked_gates_overlay_inspector_but_not_docked_inspector() {
        let ids = vec!["a".to_string(), "b".to_string()];

        let docked_blocked = mod_row_keys_blocked(false, true, false);
        assert!(!docked_blocked);
        assert_eq!(
            resolve_mod_row_key(
                ModRowKeyInput::Down,
                WorkspaceView::Game,
                false,
                docked_blocked,
                true,
                &ids,
                Some("a"),
            ),
            Some(ModRowKeyAction::MoveFocus {
                mod_id: "b".to_string(),
                index: 1,
            })
        );

        let overlay_blocked = mod_row_keys_blocked(false, true, true);
        assert!(overlay_blocked);
        for input in [
            ModRowKeyInput::Up,
            ModRowKeyInput::Down,
            ModRowKeyInput::Space,
            ModRowKeyInput::Enter,
        ] {
            assert_eq!(
                resolve_mod_row_key(
                    input,
                    WorkspaceView::Game,
                    false,
                    overlay_blocked,
                    true,
                    &ids,
                    Some("a"),
                ),
                None
            );
        }

        assert!(!mod_row_keys_blocked(false, false, true));
        assert!(mod_row_keys_blocked(true, false, false));
    }

    #[test]
    fn derived_cache_reuses_arc_and_counts_without_rebuilding() {
        let (mut model, dir) = sample_model();
        let (merged_before, filtered_before) = model.cache_stats();

        let merged1 = model.merged_mods("gtfo");
        assert_eq!(model.cache_stats(), (merged_before + 1, filtered_before));

        let counts1 = model.counts_for_game("gtfo");
        let merged2 = model.merged_mods("gtfo");
        assert!(std::sync::Arc::ptr_eq(&merged1, &merged2));
        assert_eq!(model.cache_stats(), (merged_before + 1, filtered_before));
        assert_eq!(
            counts1,
            GameCounts {
                all: 5,
                installed: 3,
                enabled: 2,
                updates: 1,
            }
        );

        let filtered1 = model.filtered_mods("gtfo");
        let filtered2 = model.filtered_mods("gtfo");
        assert!(std::sync::Arc::ptr_eq(&merged1, &filtered1));
        assert!(std::sync::Arc::ptr_eq(&filtered1, &filtered2));
        assert_eq!(model.cache_stats().0, merged_before + 1);

        model.search_query = "  ALICE  ".into();
        let search1 = model.filtered_mods("gtfo");
        let builds_after_search = model.cache_stats();
        assert_eq!(search1.len(), 1);
        assert_eq!(search1[0].id, "z-plugin");

        model.search_query = "ALICE".into();
        let search2 = model.filtered_mods("gtfo");
        assert!(std::sync::Arc::ptr_eq(&search1, &search2));
        assert_eq!(model.cache_stats(), builds_after_search);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derived_cache_invalidates_on_catalog_game_state_filter_search_and_game_id() {
        let (mut model, dir) = sample_model();
        let initial_rev = model.state_revision();
        let initial_merged = model.merged_mods("gtfo");
        let initial_filtered = model.filtered_mods("gtfo");
        assert_eq!(model.cache_stats().0, 1);

        // Filter change invalidates filtered cache without rebuilding merged cache.
        model.filter = ModFilter::Updates;
        let updates_only = model.filtered_mods("gtfo");
        assert!(!std::sync::Arc::ptr_eq(&initial_filtered, &updates_only));
        assert_eq!(updates_only.len(), 1);
        assert_eq!(updates_only[0].id, "z-plugin");
        assert_eq!(model.cache_stats().0, 1);

        // Search change invalidates filtered cache without rebuilding merged cache.
        model.filter = ModFilter::All;
        model.search_query = "coop".into();
        let coop_only = model.filtered_mods("gtfo");
        assert_eq!(coop_only.len(), 1);
        assert_eq!(coop_only[0].id, "m-other");
        assert_eq!(model.cache_stats().0, 1);

        // GameState mutation bumps revision and invalidates merged + counts + filtered.
        model.search_query.clear();
        let mut updated_gs = model.game_state("gtfo").cloned().unwrap_or_default();
        updated_gs.mods.insert(
            "z-plugin".into(),
            installed_mod("z-plugin", "Zeta", "2.0.0", "plugin", false, ModStatus::Ok),
        );
        let mut middle_inst = installed_mod(
            "m-other",
            "Beta Mod",
            "1.2.0",
            "plugin",
            true,
            ModStatus::MissingPayload,
        );
        middle_inst.conflicts = vec!["z-plugin".into()];
        updated_gs.mods.insert("m-other".into(), middle_inst);
        model.set_game_state("gtfo".into(), updated_gs);
        assert!(model.state_revision() > initial_rev);

        let rev_after_gs = model.state_revision();
        let merged_after_gs = model.merged_mods("gtfo");
        assert!(!std::sync::Arc::ptr_eq(&initial_merged, &merged_after_gs));
        assert_eq!(
            model.counts_for_game("gtfo"),
            GameCounts {
                all: 5,
                installed: 4,
                enabled: 2,
                updates: 0,
            }
        );
        let middle = merged_after_gs
            .iter()
            .find(|m| m.id == "m-other")
            .expect("m-other");
        assert_eq!(middle.status, ModStatus::MissingPayload);
        let zeta = merged_after_gs
            .iter()
            .find(|m| m.id == "z-plugin")
            .expect("z-plugin");
        assert_eq!(zeta.active_conflicts, vec!["m-other".to_string()]);

        // Catalog mutation bumps revision and updates another game independently.
        let mut next_cat = model.catalog().cloned().expect("catalog");
        next_cat.games.push(Game {
            id: "ror2".into(),
            name: "Risk of Rain 2".into(),
            detect: GameDetect {
                steam_app_id: Some(632360),
                steam_folder_name: Some("Risk of Rain 2".into()),
                executable: "Risk of Rain 2.exe".into(),
            },
        });
        let mut ror2_core = catalog_mod(
            "r-core",
            "RoR2 Core",
            "1.0.0",
            Some("framework"),
            "Core framework",
            Some("Dev"),
            &["core"],
        );
        ror2_core.game_id = "ror2".into();
        next_cat.mods.push(ror2_core);
        if let Some(z) = next_cat.mods.iter_mut().find(|m| m.id == "z-plugin") {
            z.version = "3.0.0".into();
        }
        model.apply_catalog(next_cat);
        assert!(model.state_revision() > rev_after_gs);
        assert_eq!(model.counts_for_game("gtfo").updates, 1);

        let ror2_filtered = model.filtered_mods("ror2");
        assert_eq!(ror2_filtered.len(), 1);
        assert_eq!(ror2_filtered[0].id, "r-core");
        assert_eq!(model.counts_for_game("ror2").all, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derived_cache_preserves_case_insensitive_sort_order_and_unicode_search() {
        let (engine, dir) = test_engine();
        let mut model = AppModel::new(engine);
        let mk_g1 = |id, name, role, author, tags| {
            let mut m = catalog_mod(id, name, "1.0.0", role, "", author, tags);
            m.game_id = "g1".into();
            m
        };
        model.apply_catalog(Catalog {
            schema_version: 2,
            catalog_id: "cat".into(),
            catalog_name: "SortTest".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "g1".into(),
                name: "Game 1".into(),
                detect: GameDetect {
                    steam_app_id: Some(1),
                    steam_folder_name: None,
                    executable: "g1.exe".into(),
                },
            }],
            mods: vec![
                mk_g1("p-z", "beta", None, Some("Élodie"), &["Café"]),
                mk_g1("p-b", "Alpha", None, None, &[]),
                mk_g1("p-a", "alpha", None, None, &[]),
                mk_g1("l-1", "ZebraLib", Some("library"), None, &[]),
                mk_g1("f-1", "ZuluFW", Some("framework"), None, &[]),
            ],
        });

        let merged = model.merged_mods("g1");
        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["f-1", "l-1", "p-a", "p-b", "p-z"]);

        model.search_query = "élodie".into();
        let by_author = model.filtered_mods("g1");
        assert_eq!(by_author.len(), 1);
        assert_eq!(by_author[0].id, "p-z");

        model.search_query = "CAFÉ".into();
        let by_tag = model.filtered_mods("g1");
        assert_eq!(by_tag.len(), 1);
        assert_eq!(by_tag[0].id, "p-z");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mod_role_filter_classifies_known_none_and_unrecognized_roles() {
        let mk = |role: Option<&str>| {
            let mut item = MergedModItem {
                id: "m".into(),
                game_id: "gtfo".into(),
                name: "M".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: "1.0.0".into(),
                installed_version: None,
                role: role.map(Into::into),
                tags: Vec::new(),
                requires: Vec::new(),
                min_app_version: None,
                requires_app_update: false,
                recommends: Vec::new(),
                active_conflicts: Vec::new(),
                download_size: None,
                installed: None,
                enabled: false,
                status: ModStatus::Ok,
                has_update: false,
                unlisted: false,
                unsupported_strategy: false,
            };
            item.role = role.map(Into::into);
            item
        };

        for dep_role in [Some("framework"), Some("LIBRARY"), Some("  Library ")] {
            let item = mk(dep_role);
            assert!(ModRoleFilter::All.matches(&item));
            assert!(!ModRoleFilter::ModsOnly.matches(&item));
            assert!(ModRoleFilter::LibrariesAndFrameworks.matches(&item));
        }

        for mod_role in [
            Some("plugin"),
            Some("PLUGIN"),
            None,
            Some(""),
            Some("custom-role"),
        ] {
            let item = mk(mod_role);
            assert!(ModRoleFilter::All.matches(&item));
            assert!(ModRoleFilter::ModsOnly.matches(&item));
            assert!(!ModRoleFilter::LibrariesAndFrameworks.matches(&item));
        }
    }

    #[test]
    fn mod_state_filter_matches_enabled_disabled_not_installed_and_attention_reasons() {
        let base = || MergedModItem {
            id: "m".into(),
            game_id: "gtfo".into(),
            name: "M".into(),
            summary: String::new(),
            description: None,
            author: None,
            version: "1.0.0".into(),
            installed_version: None,
            role: Some("plugin".into()),
            tags: Vec::new(),
            requires: Vec::new(),
            min_app_version: None,
            requires_app_update: false,
            recommends: Vec::new(),
            active_conflicts: Vec::new(),
            download_size: None,
            installed: None,
            enabled: false,
            status: ModStatus::Ok,
            has_update: false,
            unlisted: false,
            unsupported_strategy: false,
        };

        let not_installed = base();
        assert!(ModStateFilter::All.matches(&not_installed));
        assert!(ModStateFilter::NotInstalled.matches(&not_installed));
        assert!(!ModStateFilter::Enabled.matches(&not_installed));
        assert!(!ModStateFilter::Disabled.matches(&not_installed));
        assert!(!ModStateFilter::NeedsAttention.matches(&not_installed));

        let mut enabled_clean = base();
        enabled_clean.installed = Some(installed_mod(
            "m",
            "M",
            "1.0.0",
            "plugin",
            true,
            ModStatus::Ok,
        ));
        enabled_clean.enabled = true;
        assert!(ModStateFilter::Enabled.matches(&enabled_clean));
        assert!(!ModStateFilter::Disabled.matches(&enabled_clean));
        assert!(!ModStateFilter::NotInstalled.matches(&enabled_clean));
        assert!(!ModStateFilter::NeedsAttention.matches(&enabled_clean));

        let mut disabled_clean = base();
        disabled_clean.installed = Some(installed_mod(
            "m",
            "M",
            "1.0.0",
            "plugin",
            false,
            ModStatus::Ok,
        ));
        assert!(ModStateFilter::Disabled.matches(&disabled_clean));
        assert!(!ModStateFilter::Enabled.matches(&disabled_clean));
        assert!(!ModStateFilter::NeedsAttention.matches(&disabled_clean));

        let mut with_update = enabled_clean.clone();
        with_update.has_update = true;
        assert!(ModStateFilter::NeedsAttention.matches(&with_update));

        let mut missing_payload = disabled_clean.clone();
        missing_payload.status = ModStatus::MissingPayload;
        assert!(ModStateFilter::NeedsAttention.matches(&missing_payload));

        let mut drifted = enabled_clean.clone();
        drifted.status = ModStatus::Drifted;
        assert!(ModStateFilter::NeedsAttention.matches(&drifted));

        let mut conflicted = base();
        conflicted.active_conflicts = vec!["other".into()];
        assert!(ModStateFilter::NeedsAttention.matches(&conflicted));

        let mut app_update = base();
        app_update.requires_app_update = true;
        assert!(ModStateFilter::NeedsAttention.matches(&app_update));

        let mut unsupported = base();
        unsupported.unsupported_strategy = true;
        assert!(ModStateFilter::NeedsAttention.matches(&unsupported));
    }

    #[test]
    fn facet_counts_and_derived_cache_invalidation_and_reuse() {
        let (mut model, dir) = sample_model();

        // Default counts across all 5 sample mods:
        // b-fw (framework, enabled, Drifted), a-lib (library, not installed),
        // z-plugin (plugin, enabled, has_update), m-other (None, not installed),
        // unlisted-x (unlisted, disabled, MissingPayload).
        let c0 = model.facet_counts("gtfo");
        assert_eq!(
            c0,
            FacetCounts {
                all_types: 5,
                mods_only: 3,
                libraries_and_frameworks: 2,
                all_states: 5,
                enabled: 2,
                disabled: 1,
                not_installed: 2,
                needs_attention: 3,
            }
        );

        let initial_filtered = model.filtered_mods("gtfo");
        let stats_initial = model.cache_stats();

        // Changing role_filter invalidates filtered cache without rebuilding merged cache.
        model.role_filter = ModRoleFilter::ModsOnly;
        let mods_only = model.filtered_mods("gtfo");
        assert!(!std::sync::Arc::ptr_eq(&initial_filtered, &mods_only));
        assert_eq!(mods_only.len(), 3);
        let stats_after_role = model.cache_stats();
        assert_eq!(stats_after_role.0, stats_initial.0);
        assert_eq!(stats_after_role.1, stats_initial.1 + 1);

        // Repeated call with unchanged facets reuses cached Arc without rebuild.
        let mods_only_again = model.filtered_mods("gtfo");
        assert!(std::sync::Arc::ptr_eq(&mods_only, &mods_only_again));
        assert_eq!(model.cache_stats(), stats_after_role);

        // Cross-facet counts: with role=ModsOnly and state=Enabled,
        // Type counts reflect tab + state=Enabled + search (b-fw + z-plugin = 2 total: 1 mod, 1 fw/lib),
        // State counts reflect tab + role=ModsOnly + search (z-plugin enabled, unlisted-x disabled, m-other not installed).
        model.state_filter = ModStateFilter::Enabled;
        let mods_enabled = model.filtered_mods("gtfo");
        assert_eq!(mods_enabled.len(), 1);
        assert_eq!(mods_enabled[0].id, "z-plugin");
        assert_eq!(model.cache_stats().0, stats_initial.0);
        assert_eq!(model.cache_stats().1, stats_after_role.1 + 1);

        let cross = model.facet_counts("gtfo");
        assert_eq!(
            cross,
            FacetCounts {
                all_types: 2,
                mods_only: 1,
                libraries_and_frameworks: 1,
                all_states: 3,
                enabled: 1,
                disabled: 1,
                not_installed: 1,
                needs_attention: 2,
            }
        );

        // Search query narrows both cross-facet groups without breaking counts.
        model.search_query = "bepinex".into();
        let search_cross = model.facet_counts("gtfo");
        assert_eq!(
            search_cross,
            FacetCounts {
                all_types: 1,
                mods_only: 0,
                libraries_and_frameworks: 1,
                all_states: 0,
                enabled: 0,
                disabled: 0,
                not_installed: 0,
                needs_attention: 0,
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_game_and_reset_mod_filters_clear_active_facets() {
        let (mut model, dir) = sample_model();
        model.role_filter = ModRoleFilter::LibrariesAndFrameworks;
        model.state_filter = ModStateFilter::NeedsAttention;
        assert!(model.has_active_mod_filters());
        assert_eq!(model.active_mod_filter_count(), 2);

        assert!(model.reset_mod_filters());
        assert!(!model.has_active_mod_filters());
        assert_eq!(model.active_mod_filter_count(), 0);
        assert!(!model.reset_mod_filters());

        model.role_filter = ModRoleFilter::ModsOnly;
        model.state_filter = ModStateFilter::Disabled;
        model.select_game("gtfo", ModFilter::Updates);
        assert_eq!(model.role_filter, ModRoleFilter::All);
        assert_eq!(model.state_filter, ModStateFilter::All);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
