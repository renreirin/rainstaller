mod ops;
mod shortcuts;
#[cfg(test)]
mod tests;

pub use ops::*;
pub use shortcuts::*;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use rainstaller_core::{
    AppUpdateStatus, AppliedUpdate, Catalog, CatalogMeta, CatalogSource, Config, CoreEngine,
    DetectResult, Game, GameState, InstalledMod, ModSort, ModSortDir, ModStatus, VerifyResult,
};

use crate::theme::{BackdropMode, ThemePreference};

fn has_valid_logical_bounds(b: rainstaller_core::WindowBounds) -> bool {
    b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.width > 0.0
        && b.height > 0.0
}

/// Computes the next persisted `WindowBounds`, preserving the last normal logical rect when
/// minimized or maximized while keeping Win32 `normal_rect` and `maximized` up to date.
pub fn next_persisted_window_bounds(
    previous: Option<rainstaller_core::WindowBounds>,
    current: rainstaller_core::WindowBounds,
    is_minimized: bool,
    placement: Option<(rainstaller_core::PhysicalRect, bool)>,
) -> Option<rainstaller_core::WindowBounds> {
    if is_minimized {
        return previous.map(|prev| match placement {
            Some((normal_rect, maximized)) => rainstaller_core::WindowBounds {
                maximized,
                normal_rect: Some(normal_rect),
                ..prev
            },
            None => prev,
        });
    }
    if !has_valid_logical_bounds(current) {
        return previous;
    }

    let maximized = placement.map(|(_, m)| m).unwrap_or(current.maximized);

    if maximized {
        let base = previous
            .filter(|p| has_valid_logical_bounds(*p))
            .unwrap_or(current);
        let normal_rect = placement
            .map(|(r, _)| r)
            .or(current.normal_rect)
            .or_else(|| previous.and_then(|p| p.normal_rect));
        return Some(rainstaller_core::WindowBounds {
            x: base.x,
            y: base.y,
            width: base.width,
            height: base.height,
            maximized: true,
            normal_rect,
        });
    }

    let normal_rect = placement.map(|(r, _)| r).or(current.normal_rect);
    Some(rainstaller_core::WindowBounds {
        x: current.x,
        y: current.y,
        width: current.width,
        height: current.height,
        maximized: false,
        normal_rect,
    })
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
    pub config_dir: Option<PathBuf>,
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
    sort: ModSort,
    sort_dir: ModSortDir,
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
    pub launch_options_dialog: Option<LaunchOptionsDialogState>,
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
            system_prefers_reduced_motion: crate::platform_win::system_prefers_reduced_motion(),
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
            launch_options_dialog: None,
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

    pub fn game_state_ids(&self) -> impl Iterator<Item = &str> {
        self.game_states.keys().map(String::as_str)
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
            || self.launch_options_dialog.is_some()
    }

    pub fn clear_dismissible_launch_options(&mut self) {
        if self
            .launch_options_dialog
            .as_ref()
            .is_some_and(|d| !d.saving)
        {
            self.launch_options_dialog = None;
        }
    }

    pub fn can_open_sibling_dialog(&self, launch_options_dialog_active: bool) -> bool {
        self.launch_options_dialog.is_none() && !launch_options_dialog_active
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
        folder.active_path().is_some()
            && folder.is_verified()
            && !ops.is_game_locked(game_id)
            && !ops.is_launch_options_saving(game_id)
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

        paired.sort_by(|(a, ka), (b, kb)| compare_default(a, ka, b, kb));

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
        let sort = self.config.mod_sort;
        let sort_dir = self.config.mod_sort_dir;
        {
            let cache = self.derived_cache.borrow();
            if let Some(entry) = cache.filtered.as_ref()
                && entry.game_id == game_id
                && entry.revision == self.state_revision
                && entry.filter == self.filter
                && entry.role_filter == self.role_filter
                && entry.state_filter == self.state_filter
                && entry.sort == sort
                && entry.sort_dir == sort_dir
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
                && sort == ModSort::Default
                && sort_dir == ModSortDir::Asc
            {
                Arc::clone(&merged.items)
            } else {
                let tokens = tokenize_search_query(query_trimmed);
                let mut matched: Vec<(&MergedModItem, &ModSearchKey)> = merged
                    .items
                    .iter()
                    .zip(merged.search_keys.iter())
                    .filter(|(item, _)| {
                        matches_tab(self.filter, item)
                            && self.role_filter.matches(item)
                            && self.state_filter.matches(item)
                    })
                    .filter(|(_, key)| tokens.is_empty() || matches_search_tokens(key, &tokens))
                    .collect();
                if !(sort == ModSort::Default && sort_dir == ModSortDir::Asc) {
                    matched.sort_by(|(a, ka), (b, kb)| compare_mods(a, ka, b, kb, sort, sort_dir));
                }
                let filtered: Vec<MergedModItem> =
                    matched.into_iter().map(|(item, _)| item.clone()).collect();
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
            sort,
            sort_dir,
            query_trimmed: query_trimmed.to_string(),
            items: Arc::clone(&items),
        });
        items
    }

    /// Live cross-facet counts from cached `CachedMergedGame` without per-item lowercasing.
    pub fn facet_counts(&self, game_id: &str) -> FacetCounts {
        self.ensure_merged_cached(game_id);
        let tokens = tokenize_search_query(self.search_query.trim());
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
            if !tokens.is_empty() && !matches_search_tokens(key, &tokens) {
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

pub(crate) fn tokenize_search_query(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn matches_search_key(key: &ModSearchKey, token_lower: &str) -> bool {
    key.name_lower.contains(token_lower)
        || key.summary_lower.contains(token_lower)
        || key
            .author_lower
            .as_deref()
            .is_some_and(|a| a.contains(token_lower))
        || key.id_lower.contains(token_lower)
        || key.tags_lower.iter().any(|t| t.contains(token_lower))
}

fn matches_search_tokens(key: &ModSearchKey, tokens: &[String]) -> bool {
    tokens
        .iter()
        .all(|token| matches_search_key(key, token.as_str()))
}

fn status_rank(item: &MergedModItem) -> u8 {
    let has_non_update_attention = (item.installed.is_some() && item.status != ModStatus::Ok)
        || !item.active_conflicts.is_empty()
        || item.requires_app_update
        || item.unsupported_strategy;
    if has_non_update_attention {
        0
    } else if item.has_update {
        1
    } else if item.installed.is_some() && item.enabled {
        2
    } else if item.installed.is_some() {
        3
    } else {
        4
    }
}

fn effective_mod_size(item: &MergedModItem) -> Option<u64> {
    item.download_size.or_else(|| {
        item.installed
            .as_ref()
            .filter(|m| !m.files.is_empty())
            .map(|m| {
                m.files
                    .iter()
                    .fold(0u64, |acc, f| acc.saturating_add(f.size))
            })
    })
}

fn compare_default(
    a: &MergedModItem,
    ka: &ModSearchKey,
    b: &MergedModItem,
    kb: &ModSearchKey,
) -> std::cmp::Ordering {
    role_rank(a.role.as_deref())
        .cmp(&role_rank(b.role.as_deref()))
        .then_with(|| ka.name_lower.cmp(&kb.name_lower))
        .then_with(|| a.id.cmp(&b.id))
}

fn compare_mods(
    a: &MergedModItem,
    ka: &ModSearchKey,
    b: &MergedModItem,
    kb: &ModSearchKey,
    sort: ModSort,
    dir: ModSortDir,
) -> std::cmp::Ordering {
    match sort {
        ModSort::Default => {
            let ord = compare_default(a, ka, b, kb);
            if dir == ModSortDir::Desc {
                ord.reverse()
            } else {
                ord
            }
        }
        ModSort::Name => {
            let ord = ka
                .name_lower
                .cmp(&kb.name_lower)
                .then_with(|| a.id.cmp(&b.id));
            if dir == ModSortDir::Desc {
                ord.reverse()
            } else {
                ord
            }
        }
        ModSort::Status => {
            let ra = status_rank(a);
            let rb = status_rank(b);
            let primary = match dir {
                ModSortDir::Asc => ra.cmp(&rb),
                ModSortDir::Desc => rb.cmp(&ra),
            };
            primary.then_with(|| compare_default(a, ka, b, kb))
        }
        ModSort::Size => {
            let primary = match (effective_mod_size(a), effective_mod_size(b)) {
                (Some(sa), Some(sb)) => match dir {
                    ModSortDir::Asc => sa.cmp(&sb),
                    ModSortDir::Desc => sb.cmp(&sa),
                },
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            primary
                .then_with(|| ka.name_lower.cmp(&kb.name_lower))
                .then_with(|| a.id.cmp(&b.id))
        }
    }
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
