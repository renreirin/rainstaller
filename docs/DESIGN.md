# Rainstaller Design and Architecture

> Version: `v0.1.10`  
> Stack: Rust 2024 + GPUI (`gpui-kit`) + Tokio  
> Repository: `https://github.com/renreirin/Rainstaller`  
> Related docs: [PRODUCT.md](PRODUCT.md)

## 1. Overview

Rainstaller is a Windows desktop mod installer for curated PC game catalogs (GTFO, R.E.P.O., Lethal Company, and other BepInEx/DLL/archive games). The workspace has two crates:

- `rainstaller-core`: async engine for catalogs, Steam detection, HTTPS streaming downloads, archive extraction, direct-install deployment, integrity checks, config/state persistence, and self-updates.
- `rainstaller-ui`: native Windows 11 Fluent desktop app built with GPUI (`gpui-kit`). A shared Tokio runtime in `bridge.rs` runs core tasks and forwards events into GPUI.

Goals:

- Single native Windows executable (`Rainstaller.exe`), no WebView2 or Electron.
- Same-volume storage: downloads, extracted temp files, disabled mods, and backups stay inside `<GameDir>\.rainstaller\` alongside the game.
- Reversible lifecycle: `state.json` tracks every deployed file so disabling or uninstalling restores backed-up original game files cleanly.
- Explicit failures: typed `AppError` codes, RAII staging cleanup, HTTPS-only requests and redirects, and `CancellationToken` checks in async and blocking loops.

Out of scope for `v0.1.10`: launcher patches (PrismLauncher, Steam), `minecraft-prism` install strategy, public mod marketplace browsing (Thunderstore, Nexus Mods, Modrinth), drag-and-drop imports, named modpack profiles (co-op sharing uses stateless `RAIN1-...` codes), and non-Windows runtime support.

## 2. Workspace layout

```text
Cargo.toml
crates/
├── rainstaller-core/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs          # CoreEngine facade (launch_game, config open/reveal, vanilla switch, loadout, updater lifecycle), StageDir RAII, remove_empty_tmp_dir
│       ├── error.rs        # thiserror AppError (including ERR_GAME_RUNNING) and Windows lock-error mapping
│       ├── config.rs       # atomic config.toml persistence (ConfigStore), mod_sort/dir, game_launch_options, updater prefs, validate_window_bounds, validate_physical_rect
│       ├── catalog.rs      # HTTPS catalog fetch, ETag revalidation and offline copy, schema v2 DAG validation
│       ├── steam.rs        # SteamPath registry read, libraryfolders.vdf, appmanifest parser, is_steam_managed_install
│       ├── download.rs     # streaming HTTPS downloader, .part file, SHA-256, cancel
│       ├── extract.rs      # archive/file staging, zip-slip and metadata filtering
│       ├── state.rs        # state.json store, deployed manifests, vanilla_snapshot, backup index
│       ├── deploy.rs       # DeployEngine entry point, ensure_game_not_running guardrail, and submodule wiring
│       ├── deploy/         # fs_ops, graph, install, loadout_apply, manage, update, tests
│       ├── loadout.rs      # RAIN1-... share code codec (base64/flate2/crc32fast), looks_like_loadout_code, export helper, diff planner
│       ├── reconcile.rs    # fast drift check and deep SHA-256 verification
│       ├── updater.rs      # GitHub Releases ETag check, throttle, 3x SHA-256 verified Windows swap (--updated)
│       ├── updater_state.rs # %LOCALAPPDATA%\Rainstaller\updates\state.json cache store and exe cleanup
│       └── platform.rs     # Explorer open/reveal, safe config file open, config dir probe, Toolhelp running-process check, CommandLineToArgvW launch args, LaunchOutcome, hidden cmd launcher
└── rainstaller-ui/
    ├── Cargo.toml          # [[bin]] name = "Rainstaller", winresource build dep
    ├── build.rs            # embeds icon.ico and version metadata via winresource
    ├── assets/appicon-64.png # top-bar, update dialog, and Settings About icon
    ├── assets/icon.ico     # squircle Snowberry White + mint-teal geometric icon (16–256px)
    └── src/
        ├── main.rs         # GPUI entry, panic hook and fatal startup MessageBoxW, --updated flag, startup bounds/backdrop restore, bundled icons (+ source-scan guard), transparent root plugin
        ├── bridge.rs       # shared Tokio runtime and async-channel CoreEvent forwarder
        ├── caption.rs      # 48px title bar and custom 46×32 Windows caption controls
        ├── diagnostics.rs  # 4 KiB last-error.log writer, native MessageBoxW error dialog, allowlisted DiagnosticSnapshot formatter
        ├── platform_win.rs # Win32 DWM 22H2+ backdrop, WM_SETICON icons, live theme/accent/reduced-motion subclass, multi-DPI WINDOWPLACEMENT/work-area helpers, Windows build/UBR query
        ├── motion/         # mod.rs (Fluent 2 durations, cubic-bezier curves, MotionCue, reduced-motion policy), icon.rs (IconMotions, hover/swap micro-motion)
        ├── state/          # mod.rs (AppModel, DerivedModCache, sort/tokenized search, facet filters, dialog/import state), ops.rs (OpsModel), shortcuts.rs (key bindings, FocusPane, resolvers), tests.rs
        ├── theme.rs        # Fluent 2 ShellPalette tokens, radii, typography, theme/scrollbar helpers
        ├── controls.rs     # Fluent 2 buttons, menu_button/menu_trigger, shared dialog chrome, switch (BaseButton), inputs, state_pill, keycap, tooltip, spinner
        ├── menus.rs        # custom Fluent 2 FlyoutMenu (checked/meta/keep_open, 150ms ease_out fade + 4px directional nudge, viewport flip/clamp, "FlyoutMenu" key isolation)
        ├── segmented.rs    # sliding translucent segmented switcher
        ├── toasts.rs       # isolated ToastOverlay entity (bottom-right shadow-free Fluent 2 notifications)
        ├── window.rs       # RainstallerWindow root state, render wiring, key handlers, focus traps
        ├── window/         # chrome, game_ops, loadout_ops, mod_ops, navigation, updater_ops
        ├── home.rs         # Home dashboard (WorkspaceView::Home), Import loadout CTA, staggered game cards (with Shift+F10 anchor bounds), Accent Play CTA, attention banner
        ├── sidebar.rs      # resizable 184px (80..320px) sidebar with Menu toggle, Home nav, scrollable Games rail, Settings
        ├── status_bar.rs   # transparent content footer: version/update pill (left, View/Dismiss menu + Shift+F10 bounds) + clickable catalog pill (right)
        ├── game_header.rs  # responsive header (840px overflow): folder chip + Open config folder, Refresh, Loadout menu, Disable all/Restore, Play (right-click launch menu), Update All/Cancel, shared game context menu
        ├── mod_toolbar.rs  # segmented filter (All / Installed / Updates), static Filter + left-side Clear filters, Type/State flyout, persisted Sort flyout, and tokenized search
        ├── mod_list.rs     # grouped mod cards, context menu (right-click & Shift+F10), keyboard focus ring, empty-state facet gating, tooltips, inline progress, toggle switch
        ├── inspector/      # mod.rs (side pane or <860px focus-trapped overlay drawer, focus management), cards.rs (BaseButton dep/rec/conflict/files cards, safe config open/reveal, MotionReveal)
        ├── action_dialog.rs # 420px focus-trapped confirm dialogs with explicit Enter/Esc policies (cascade, conflicts, missing deps, GameRunning, file-locked Open folder, folder switch, UnmanagedNotice)
        ├── launch_options_dialog.rs # per-game launch mode (Auto/Steam/Direct), live Direct args validation, Steam detection hint, and first-run launch choice modal
        ├── loadout_dialog.rs # 620px two-step RAIN1-... import dialog (also triggered by global Ctrl+V), frozen preview diff, keep-extra-mods toggle, progress
        ├── update_dialog.rs # 620px unified Update and What's New dialog with release notes, Enter/Esc policies, and install/restart actions
        ├── release_notes.rs # GitHub release notes parser and TextView::markdown renderer
        └── settings.rs     # Appearance, Game Folders, Catalog Source, Updates toggles, About, Diagnostics export, synced Keyboard shortcuts card
```

## 3. Core rules and concurrency

- Both crates use Rust `edition = "2024"`.
- `rainstaller-core` defines `AppError` with `thiserror::Error` and does not depend on `anyhow`. `anyhow` stays at the `rainstaller-ui` binary edge.
- Blocking `std::fs`, `zip`, `sha2`, and Win32 calls run inside `tokio::task::spawn_blocking`.
- `tokio_util::sync::CancellationToken` threads through async awaits (`tokio::select! { biased; ... }`) and blocking loops (checked per chunk and archive entry).
- `bridge.rs` hosts one multi-threaded Tokio runtime and forwards `CoreEvent` variants (`DownloadProgress`, `AppUpdateStatus`, `LoadoutProgress`, `ModOp`, `StateChanged`, `CatalogSource`) to GPUI over `async-channel`.

## 4. Storage layout

Only metadata sits in `%APPDATA%\Rainstaller\`:

```text
%APPDATA%\Rainstaller\
├── config.toml          # schema_version = 1, theme, backdrop_mode, animations, sidebar_collapsed, sidebar_width, window_bounds, mod_sort/dir, game_launch_options, updater prefs, catalog_url, game_folders
├── catalog-cache.json   # last validated catalog + ETag metadata
└── state.json           # installed mod manifests, enabled flags, vanilla_snapshot, backup index

%LOCALAPPDATA%\Rainstaller\
├── last-error.log       # last fatal startup or panic error (overwrite-capped at 4 KiB)
└── updates\
    ├── state.json           # updater ETag, last_check_unix/ok, cached_release, announced_version, pending, applied
    └── Rainstaller-<ver>.exe # pre-downloaded update verified prior to same-volume swap
```

Staging, disabled mods, and backups stay inside the game directory:

```text
<GameDir>\.rainstaller\
├── tmp\<op-id>\         # per-op download/extract staging (removed by StageDir; empty tmp\ pruned)
├── disabled\<mod-id>\   # managed files moved out while a mod is disabled
└── backups\             # original game files overwritten on deploy
```

Same-volume placement lets installs and toggles rename files directly instead of copying across drives or leaving archives in `%APPDATA%` or `%TEMP%`.

## 5. Catalog schema (`schemaVersion: 2`)

Default URL: `https://dl.reir.in/rainstaller/v2/catalog.json` (served from Cloudflare R2; compiled from modular per-game/per-mod JSON files in `renreirin/Rainstaller-catalog`).

`catalog_url` lives in `config.toml` and can be edited or reset in Settings. Normal fetches send `If-None-Match` with the saved `ETag`; manual refresh requests a fresh copy. On network failure, `CatalogClient` falls back to `catalog-cache.json` and emits `CatalogSource::Cache`. Non-v2 offline caches are discarded on load.

Validation rules:

- `schemaVersion` must equal `2` (higher values return `ERR_SCHEMA_UNSUPPORTED`).
- Optional `minAppVersion` (SemVer 2.0): catalog-level mismatch returns `ERR_SCHEMA_UNSUPPORTED`; per-mod mismatch sets `requires_app_update = true` and blocks install/enable/update.
- Every `mod.gameId` must match a declared `game.id`.
- `mod.requires`, `mod.conflicts`, and `mod.recommends` must be duplicate-free, non-self, same-game, and pairwise disjoint. `requires` must be acyclic (3-color DFS), and no mod's transitive `requires` closure may contain a conflicting pair. `mod.conflicts` is enforced symmetrically against enabled mods (`ERR_MOD_CONFLICT`); `mod.recommends` is shown in the inspector.
- `download.urls` must be non-empty, unique, `https://` mirror URLs; `download.sizeBytes` (`> 0`) and lowercase 64-hex `download.sha256` are required. Downloads fall back across mirrors on retryable remote/integrity errors.
- `install.type` supports `"file"` and `"archive"`. Unknown types mark only that entry `unsupported_strategy = true`.
- Archive extraction filters to `archiveRoot` (when set), strips `stripComponents` leading segments, errors if either yields 0 staged files, and skips root-level Thunderstore metadata case-insensitively (`manifest.json`, `icon.png`, `readme.md`, `changelog.md`, `license`, `license.md`, `license.txt`).
- `targetName` is forbidden on `"archive"`; `archiveRoot` and `stripComponents` are forbidden on `"file"`.
- Update checks compare strings (`catalog.version != installed.version`) so non-SemVer versions and catalog rollbacks work.
- Installed mods removed from the remote catalog stay visible in the merged list so they can still be toggled or uninstalled.

## 6. Install and toggle lifecycle

Operations serialize per game and emit `CoreEvent::ModOp` and `CoreEvent::DownloadProgress`. All 10 mutating mod/loadout operations (`install_mod`, `update_mod`, `update_all`, `enable_mod`, `disable_mod`, `disable_all_mods`, `uninstall_mod`, `repair_mod`, `restore_vanilla_snapshot`, `apply_loadout`) run `DeployEngine::ensure_game_not_running` right after resolving the game directory, using Win32 Toolhelp (`find_running_game_process_os` and component-level `find_running_process_in_dir`) in `spawn_blocking` to reject mutations with `AppError::GameRunning` (`ERR_GAME_RUNNING`) when a process is running from inside the game folder. Read-only checks (`reconcile_game`, `verify_mod_integrity`), `launch_game`, and missing-folder orphan cleanup remain unblocked.

1. **Install:** Verify game executable exists, check `minAppVersion` (`requires_app_update`) and declared `conflicts[]` (`ERR_MOD_CONFLICT`), resolve dependencies topologically, download and verify `sizeBytes` + SHA-256 into `StageDir`, extract and check path collisions, back up unowned existing files to `.rainstaller\backups\`, commit files, and write `state.json` atomically. Installing a `framework` mod over an unmanaged `BepInEx/` directory prompts a warning first.
2. **Config preservation:** Untracked runtime files (logs, generated configs) are never deleted. Tracked files matching `BepInEx/config/**` or `install.preservePaths` are hash-checked against the deployed manifest; user-modified files survive disable and update, and stay on uninstall unless `remove_modified_configs` is checked.
3. **Disable:** Check enabled dependents (`ERR_DEPENDENTS` unless `cascade`). Move managed files to `.rainstaller\disabled\<mod-id>\`, restore backed-up originals unclaimed by other enabled mods, prune empty directories, set `enabled = false`.
4. **Enable:** Check `requires_app_update`, declared `conflicts[]` (`ERR_MOD_CONFLICT`), and required dependencies (`ERR_MISSING_DEPS` unless `cascade`), check collisions, move files back from `.rainstaller\disabled\<mod-id>\` without overwriting user-modified preserved configs, set `enabled = true`.
5. **Update / Update All:** Check `requires_app_update` and declared `conflicts[]`. For enabled mods, `DeployEngine::update_mod_locked` resolves missing and disabled dependencies atomically before touching live files, rolling back on failure and handing off files moving into a newly required dependency without recording old-mod files as vanilla backups. Stage the new version into `StageDir` before touching the installed copy so failed or cancelled downloads keep the working mod intact. HTTP clients enforce 15s connect timeouts (`Downloader` adds a 30s read timeout), `PartGuard` drops after the `.part` file handle closes, and mid-stream errors cancel and await the writer task before renaming. `Update All` cancellation and `OpsModel::is_game_locked` are scoped per game; `UpdateAllResult.cancelled` reports completed and failed counts when stopped mid-batch. Keep enabled/disabled state and modified configs.
6. **Uninstall:** Disable first if enabled (honoring dependents and `remove_modified_configs`), delete `.rainstaller\disabled\<mod-id>\`, remove the entry from `state.json`.
7. **Reconcile and repair:** Opening a game runs a fast existence and size check on non-preserved deployed files (`ModStatus::Drifted`) and prunes empty `.rainstaller\tmp\`. For disabled mods, `reconcile_game`, `verify_mod_integrity`, and `check_disabled_files` also confirm `preserve && preserved_on_disable` files exist as regular files in the game folder, marking missing ones `ModStatus::MissingPayload`. `enable_mod` and `restore_vanilla_snapshot` fail early with `NotFound("payload")` before mutating disk or state. Deep verify hashes every tracked file. Repair restores missing payloads from disabled storage or re-downloads when a catalog entry exists, restoring deleted-while-disabled preserved configs into `.rainstaller\disabled\<mod-id>\` without touching intact sibling configs.
8. **Game folder switch:** `state.json` records `deployed_root` per game. `set_game_folder` and `reset_game_folder` return `ERR_ENABLED_MODS_EXIST` only when the old deployed folder still exists on disk, so the UI can offer disabling mods in the old folder first. When the old folder has been deleted, they clear orphaned mod and backup records and return the cleared mod IDs (`Result<Vec<String>>`); `disable_mod` and `uninstall_mod` likewise clean up state when the folder is missing.
9. **Reversible vanilla switch:** `GameState.vanilla_snapshot` stores the topological ID list saved by `CoreEngine::disable_all_mods` as it stashes all enabled mods in reverse topological order (leaving an existing snapshot intact if zero mods are enabled). `CoreEngine::restore_vanilla_snapshot` filters to installed disabled mods, expands transitive dependencies, enables them in topological order, and clears `vanilla_snapshot`. `install_mod`, `enable_mod`, `set_game_folder` (when changing/setting root), and `reset_game_folder` clear `vanilla_snapshot`; `uninstall_mod` and missing-folder `disable_mod` prune removed IDs.
10. **Game launch and launch options (`platform.rs`, `steam.rs`, `launch_options_dialog.rs`):** `config.toml` stores per-game `GameLaunchOptions` (`LaunchMode::{Auto, Steam, Direct}` plus optional Direct `args`, pruning default `(Auto, "")` entries). `CoreEngine::launch_game` acquires op/game locks, checks Steam ACF membership via `SteamDetector::is_steam_managed_install`, parses Direct arguments using Win32 `CommandLineToArgvW` rules (`parse_launch_args`, passed to `Command::args` without shell interpolation), validates executable containment inside `game_dir`, and returns `LaunchOutcome::{DirectExe, Steam, NeedsLaunchChoice}`. When `NeedsLaunchChoice` returns on first run, `ops.is_launching` clears immediately without cooldown and opens `launch_options_dialog.rs`; otherwise the UI shows a launch toast and holds a `2500ms` cooldown. Users can switch modes or open `Launch options…` from the Play right-click menu, game context menu, or header overflow menu.
11. **Co-op loadout sharing (`loadout.rs`, `loadout_dialog.rs`):** Exports active catalog mods for a game into a stateless `RAIN1-...` share code (URL-safe unpadded `base64` of a 4-byte big-endian `crc32fast` checksum + raw `flate2` deflate of UTF-8 `<game_id>\n<mod_ids...>` where matching `<game_id>-` prefixes are stripped; capped at `128 KiB` encoded and `64 KiB` decompressed). `looks_like_loadout_code` powers global `Ctrl+V` paste from `Home` or any `Game` view, opening the import dialog pre-filled and immediately decoding the clipboard text while silently ignoring non-loadout clipboards. `plan_loadout` builds diff buckets (`install_and_enable`, `update_and_enable`, `enable`, `disable`, `already_matched`, `unknown_in_catalog`, `internal_conflicts`, `unsupported_targets`) honoring `keep_extra_mods` and blocks apply on missing game, empty targets, internal conflicts, unsupported targets, or zero changes. The `620px` two-step import dialog (`loadout_dialog.rs`) freezes the preview diff while applying, tracks the active game op via `OpsModel::begin_game_op`/`finish_game_op`, and runs `CoreEngine::apply_loadout`. Under the game lock, `apply_loadout` checks the running-game guardrail, re-checks target support flags and live conflicts before disabling or mutating, disables conflicting/extra mods in reverse topological order, installs/updates/enables targets topologically, clears `vanilla_snapshot`, and surfaces any unmanaged `BepInEx/` warnings through `PendingDialog::UnmanagedNotice`.
12. **Mod config quick-access (`platform.rs`, `game_header.rs`, `inspector/cards.rs`):** `resolve_game_config_dir_sync` resolves `<game_dir>/BepInEx/config`, then the first existing preserved `DeployedFile` parent, then the first existing static catalog preserve glob prefix (all canonical-containment checked) and caches the result off-thread in `GameFolderInfo.config_dir` so `render()` does zero disk I/O. `Open config folder` appears beside the folder picker in wide headers and in game context/overflow menus. In inspector Deployed Files, active/preserved rows offer safe `Open` (`open_config_file`: `ShellExecuteW("open")` gated to allowlisted text/config extensions via `is_safe_config_extension`, falling back to reveal) and `Show in Explorer` (`reveal_in_explorer`: `SHOpenFolderAndSelectItems` with RAII `ILFree`/COM guard).

## 7. Self-updater (`updater.rs`, `updater_state.rs`, `update_dialog.rs`, `release_notes.rs`)

- Queries `https://api.github.com/repos/renreirin/Rainstaller/releases/latest` (HTTPS enforced on initial URLs and up to 10 redirects) with `If-None-Match` ETag revalidation.
- Skips drafts and prereleases; requires both `Rainstaller.exe` and `Rainstaller.exe.sha256` assets; compares tags with `semver::Version` (optional leading `v`/`V`). Caps release JSON at 4 MiB and checksum files at 4 KiB.
- Separates user preferences in `config.toml` (`auto_check_updates`, `auto_download_updates`, `show_whats_new`, `dismissed_update_version`) from machine cache state in `%LOCALAPPDATA%\Rainstaller\updates\state.json` (`UpdaterStore`).
- Background startup checks follow a 6h interval after success and 1h after failure (`is_auto_check_due`), and stay off in debug builds unless `RAINSTALLER_AUTO_UPDATE=1` (`auto_update_enabled_for_build`).
- Pre-downloads into `%LOCALAPPDATA%\Rainstaller\updates\Rainstaller-<ver>.exe` with strict SHA-256 verification (check 1), verifies again via `verify_cached_exe_strict` before installing (check 2), and streams `stage_verified_copy` (check 3) into `<exe_dir>\.rainstaller-update-<pid>-<counter>\` so `move /Y` stays on the same volume and fails fast on read-only directories.
- Runs `cmd.exe /C <script>` detached with `CREATE_NO_WINDOW` and null stdio. The script waits for the current PID, retries `move /Y`, relaunches with `--updated` and the target directory as CWD, deletes itself, and removes the stage directory. UI blocks updates while any mod operation is active and calls `cx.quit()` once the swap script starts.
- UX surfaces: Settings has an `Updates` card (auto-check, auto-download, What's New toggles) above the `About` card (manual Check / Download / Restart status). New versions surface via an announcement toast (once per version) and a compact bottom status-bar update pill. A unified `620px` dialog (`update_dialog.rs`) handles both `Update` and `WhatsNew { applied, just_updated }` modes (seeded via `CoreEngine::get_cached_release_notes`), rendering structured GitHub release notes through `release_notes.rs` and `TextView::markdown`.

## 8. Structured errors

`AppError::code(&self)` returns stable codes:

`ERR_CANCELLED`, `ERR_VALIDATION`, `ERR_SCHEMA_UNSUPPORTED`, `ERR_NOT_FOUND`, `ERR_BUSY`, `ERR_CONFLICT`, `ERR_MOD_CONFLICT`, `ERR_DEPENDENTS`, `ERR_MISSING_DEPS`, `ERR_ENABLED_MODS_EXIST`, `ERR_GAME_EXE_MISSING`, `ERR_SHA256_MISMATCH`, `ERR_UNSAFE_ENTRY`, `ERR_GAME_RUNNING`, `ERR_FILE_LOCKED` (Windows sharing violations 32/33), `ERR_NETWORK`, `ERR_ARCHIVE`, `ERR_IO`, `ERR_TASK_JOIN`.

`ERR_CONFLICT` (file collision) and `ERR_GAME_RUNNING` (running process in game folder) open dialogs in `action_dialog.rs`. `ERR_MOD_CONFLICT` (declared mod conflict) shows an error toast naming the conflicting enabled mod(s).

## 9. Windows packaging and visual design

### 9.1 Binary, icon, and manifest

- `crates/rainstaller-ui/Cargo.toml` sets `[[bin]] name = "Rainstaller"`, outputting `target/release/Rainstaller.exe`.
- `crates/rainstaller-ui/build.rs` uses `winresource` on Windows to embed `assets/icon.ico` (squircle Snowberry White and mint-teal raindrop-arrow, 16–256px) plus `ProductName`, `FileDescription`, `CompanyName`, `OriginalFilename`, and `InternalName`.
- `gpui` embeds the Windows manifest declaring `Common-Controls` v6, `asInvoker`, Windows 10/11 compatibility, `PerMonitorV2` DPI awareness, and `SegmentHeap`. `build.rs` omits a custom manifest to avoid a duplicate `RT_MANIFEST` (ID 24/1) linker error.
- Window defaults, multi-DPI persistence, and fatal error reporting: title `Rainstaller`, initial size `1160 × 760`, minimum `920 × 620`. Set both `titlebar.title = Some("Rainstaller".into())` in `main.rs` and `window.set_window_title("Rainstaller")` in `RainstallerWindow::new` (`window.rs`) so the native `HWND` title matches, and call `platform_win::apply_window_icons` to set explicit `ICON_BIG` and `ICON_SMALL` taskbar and Alt+Tab icons via `WM_SETICON`. `WS_SYSMENU` is stripped so `caption.rs` renders the custom `48px` title bar without duplicate Win32 caption buttons, with rounded corners requested via `DWMWCP_ROUND`. At startup, `main.rs` installs a non-panicking `std::panic::set_hook` and reports fatal startup errors by writing an overwrite-capped (4 KiB) `%LOCALAPPDATA%\Rainstaller\last-error.log` and showing a native `MessageBoxW` (`MB_OK | MB_ICONERROR`) before quitting (`diagnostics.rs`). `main.rs` loads `config.toml` before opening the window to restore `backdrop_mode`, `sidebar_collapsed`, `sidebar_width`, and `window_bounds` (including optional physical `normal_rect: Option<PhysicalRect>`). Logical bounds validate via `config::validate_window_bounds` against active `WorkArea` rectangles (keeping `WindowOptions.show = true` so GPUI's `initial_placement` stays `None` and foreground focus works), while Win32 workspace placement validates via `config::validate_physical_rect` against `platform_win::enumerate_monitor_work_areas` and restores via two-pass DPI-aware `restore_window_placement` (`GetDpiForWindow` re-pass on cross-DPI monitor moves). Runtime resize/move and keyboard sidebar width updates debounce for `400ms`, flush on close, capture `read_window_placement` (`GetWindowPlacement`, `IsZoomed`, `IsIconic`, `WPF_RESTORETOMAXIMIZED`), and preserve normal logical `{ x, y, width, height }` when maximized or minimized (`state::next_persisted_window_bounds`); active sidebar drag resizing cancels on window deactivation.

### 9.2 Backdrop, theme, and accent

`TransparentRootSurface` clears `gpui-kit`'s opaque root background on frame 0 so native Windows 11 DWM backdrop materials show through. It sets `rem = 16px`, fallback fonts (`Segoe UI`, `Microsoft YaHei UI`, `Yu Gothic UI`, `Segoe UI Symbol`), tabular digits (`tnum`), and line height `1.4`. Typography uses `Segoe UI Variable Text` (13px), `Segoe UI Variable Display`, `Cascadia Mono` (12px), and `LABEL_WEIGHT = Medium (500)` for headings and titles. `style_library_scrollbars` applies a `10px` transparent track and `4px` resting thumb after `Theme::sync_base`.

| Mode | Enum | Win32 backdrop |
| :--- | :--- | :--- |
| Mica (default) | `BackdropMode::Mica` | `DWMSBT_MAINWINDOW` |
| Mica Alt | `BackdropMode::MicaAlt` | `DWMSBT_TABBEDWINDOW` |
| Solid | `BackdropMode::Solid` | `DWMSBT_NONE` |

`Mica` and `Mica Alt` are gated on Windows 11 22H2+ (`WIN11_22H2_BUILD = 22621`, checked via `ntdll.dll!RtlGetVersion`). On older builds, invalid HWNDs, or when DWM rejects the backdrop call, `apply_windows_backdrop` falls back to `BackdropMode::Solid`, resets DWM frame margins to `0` (`backdrop_frame_margin`), and surfaces the fallback notice in Settings.

`config.toml` defaults `theme` to `Dark` with `System` and `Light` overrides; the window initializes at `System` until config loads. Accent color comes from `UISettings::GetColorValue` (`AccentLight2` in dark mode, `AccentDark1` in light mode), falling back to clamped `DwmGetColorizationColor`, then `#4cc2ff` (dark) or `#0067c0` (light). Live system changes sync without restarting via `cx.observe_window_appearance` and a lightweight Win32 window subclass watching `WM_SETTINGCHANGE` and `WM_DWMCOLORIZATIONCOLORCHANGED` to refresh theme, accent color, and `SPI_GETCLIENTAREAANIMATION` reduced-motion state. `apply_palette_to_theme` maps `theme.radius = RADIUS_CONTROL` (`4px`), `theme.radius_lg = RADIUS_SURFACE` (`8px`), `theme.colors.accent = palette.hover`, and `theme.colors.accent_foreground = palette.ink`.

### 9.3 `ShellPalette` tokens (`crates/rainstaller-ui/src/theme.rs`)

Across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes, only `chrome_bg` changes with backdrop: transparent over `Mica`/`MicaAlt`, `window_bg` (`#202020` dark / `#f3f3f3` light) over `Solid`.

| Token | Dark | Light | Role |
| :--- | :--- | :--- | :--- |
| `chrome_bg` | transparent (Mica/Alt) / `#202020` (Solid) | transparent (Mica/Alt) / `#f3f3f3` (Solid) | Title bar and sidebar |
| `layer` | `#ffffff` 3.5% | `#ffffff` 50% | Translucent cards, workspace, segmented track |
| `layer_strong` | `#ffffff` 6% | `#ffffff` 78% | Raised capsules, icon tiles, neutral badges |
| `control_face` | `#ffffff` 6% | `#ffffff` 72% | Resting controls and inputs |
| `control_hover` | `#ffffff` 8.5% | `#fafafa` 55% | Control hover tint |
| `control_checked` | `#ffffff` 12% | `#ffffff` | Active segmented pill / checked control |
| `hover` / `hover_strong` / `press` | `#ffffff` 4.5% / 8% / 3% | `#000000` 4% / 6% / 7% | Interactive row states |
| `flyout` | `#282930` | `#fafafc` | Opaque dialogs/flyouts (blocks shadow bleed) |
| `tip` | `rgba(44,45,52,0.96)` | `rgba(252,252,253,0.96)` | Shadow-free tooltips over Mica |
| `scrim` | `#000000` 45% | `#000000` 28% | Modal backdrop scrim |
| `ink` / `muted` / `faint` | `#f1f2f6` / `#a9adbb` / `#6f7384` | `#1b1c22` / `#5b5f6d` / `#8e92a0` | Text hierarchy |
| `stroke` / `stroke_strong` | `#ffffff` 7% / 12% | `#000000` 7.5% / 14% | Hairline borders and bevel target |
| `control_edge` | `remainder(stroke, stroke_strong)` | `remainder(stroke, stroke_strong)` | 1px Fluent bottom bevel |
| `selected_bg` | `accent` 15% (`SELECTED_TINT`) | `accent` 15% (`SELECTED_TINT`) | Selected list row |
| `accent_soft_bg` | `accent` 14% | `accent` 11% | Soft accent tile wash |
| `on_accent` | `#00213b` (`accent.l > 0.56`) / `#ffffff` | `#ffffff` | Foreground on accent |
| `on_danger` | `#2a0400` | `#ffffff` | Foreground on danger |

Semantic badges and banners (`banner_*_border` uses 28% opacity; neutral badge is `muted` on `layer_strong`):

| Role | Dark fg (bg 14%) | Light fg (bg 11%) |
| :--- | :--- | :--- |
| Success | `#4fd18b` | `#1f9d55` |
| Warning | `#f4b446` | `#c27a00` |
| Danger | `#ff6a5c` | `#c42b1c` |

### 9.4 Radii, motion, and segmented switcher

Radii: `RADIUS_CONTROL = 4px`, `RADIUS_SEGMENT_ITEM = 4px`, `RADIUS_SEGMENT_PILL = 5px`, `RADIUS_CARD = 6px`, `RADIUS_SEGMENT_TRACK = 6px`, `RADIUS_SURFACE = 8px`, `RADIUS_PILL = 13px`.

Motion (`motion/mod.rs`, `motion/icon.rs`) unifies Fluent 2 durations (`FAST_MS = 120`, `MENU_MS = 150`, `BASE_MS = 180`, `SLOW_MS = 250`, `EXIT_MS = 120`), travel tokens (`NUDGE_PX = 4`, `SLIDE_PX = 8`, `HOME_STAGGER_STEP_MS = 40`, `HOME_STAGGER_CAP_MS = 240`), and curves: `ease_out` (`0.1, 0.9, 0.2, 1.0`), `ease_in` (`0.7, 0.0, 1.0, 0.5`), `ease_move` (`0.33, 0.0, 0.1, 1.0`), and `ease_overshoot` (`0.34, 1.56, 0.64, 1.0`, used for icon-swap pop-in). `MotionCue` drives `180ms` workspace view transitions and staggered Home game card entrances; `FlyoutMenu` in `menus.rs` combines a `150ms` `ease_out` opacity fade with a directional `4px` (`NUDGE_PX`) nudge on open and instant dismiss; inspector Deployed Files expands via `MotionReveal` clipped height animation (`inspector/cards.rs`). `motion/icon.rs` (`IconMotions`, `IconMotionKind`, `moving_icon`, `icon_probe`) adds hover micro-motion and icon-swap `Enter` pop-in on sidebar navigation, game header, toolbar, Home, and inspector actions—rendering static `Icon`s with zero animation frames when idle, settled, or under reduced motion, and leaving mod-list rows un-instrumented so scrolling and filtering stay instant. All motion snaps immediately when `config.animations == false` or Windows reports `SPI_GETCLIENTAREAANIMATION == 0` (`motion::effective_reduce_motion`).

Segmented switcher (`segmented.rs`): `layer` track (`6px` radius, 1px `stroke`) with a raised `control_checked` pill (`5px` outer / `4px` inner; drop shadow only when opaque `a >= 1.0`) and uniform `FontWeight::NORMAL` labels so selection never shifts widths. A `canvas` tracks container bounds and `on_prepaint` records item bounds (`GEOM_EPS = 0.5px`). Selection changes keep the transition `epoch` so pill `x`/`w` glide over `250ms` (`ease_move`) while label color blends via premultiplied sRGB `theme::mix(muted, ink, t)`; label changes or track resizes without a selection change bump `epoch` so the pill snaps instead of sliding.

### 9.5 Views, keyboard shortcuts, and accessibility

- **Primary CTAs and cues:** `Play` uses `Tone::Accent` on Home cards (alongside a `ChevronRight` affordance cue) and in the Game header (`game_header.rs`), demoting to `Tone::Plain` when `Update All` takes the Accent slot; right-clicking `Play` opens a quick launch-mode `FlyoutMenu` plus `Launch options…`. Home's header uses a standard-size `controls::button` for `Import loadout`. Game headers show a folder chip (with `ExternalLink` when set) plus a `28px` ghost `Open config folder` button beside it in wide headers, a labeled `Loadout` dropdown (`Copy loadout`, `Import loadout`), `Disable all` / `Restore (N)` (`VanillaAction`), `Refresh`, `Play`, and `Update All` (becoming `Cancel` / `Cancelling…` during an active batch). Below `840px` content width (`HEADER_COMPACT_WIDTH`), secondary actions (including `Open config folder` and `Launch options…`) collapse into a `...` overflow menu while `Play` and `Update All`/`Cancel` stay pinned.
- **Menus, filter, and sort flyouts (`menus.rs`, `mod_toolbar.rs`):** `FlyoutMenu` replaces `PopupMenu` and `ContextMenuExt` across all dropdown, filter, sort, and context menu surfaces: header `Loadout`, `Play` right-click, and `...` dropdowns, the toolbar `Filter` flyout (`Type` and `State` facets with checked marks, live cross-facet `meta` counts, `keep_open` selection, and a `Reset filters` action), the toolbar `Sort` flyout (`Default`, `Name`, `Status`, `Size` plus `Asc`/`Desc`, `keep_open`, persisted to `config.toml`; static `"Sort"` label in wide mode and `32px` icon-only below `840px`), plus mod-row, Home game card, sidebar game row, and status-bar context menus (single `RainstallerWindow` overlay layer with viewport edge flipping/clamping and an `.occlude()` backdrop). The `Filter` trigger label stays static while a left-side `Clear filters` button clears active facets without shifting the toolbar or an open flyout, preserves persisted sort, and returns focus to `Filter`. Surfaces use opaque `flyout` fill, `1px` `stroke_strong` border, `8px` outer / `4px` item radii, synchronized hover and keyboard navigation, `"FlyoutMenu"` key context isolation, and auto-close hooks on unmount, modal open, window deactivation, view/game switch, bounds change, and `Esc`.
- **Overlay inspector (`inspector/mod.rs`, `inspector/cards.rs`):** Below `860px` content width (`848px` enter / `872px` exit hysteresis), the inspector renders as an opaque `flyout` overlay drawer inside the mod-list card with a slide-only transition, leftward elevation shadow, progress-scaled scrim, `.occlude()` pointer isolation, and a keyboard focus trap (`focus_trap("inspector-overlay-pane", ...)` managed by `resolve_overlay_focus_transition`). It gates mod-list keyboard nav while open and restores window root focus when closed. Dependency rows, recommendation rows, split conflict rows, preserved-file `Open` / `Show in Explorer` buttons, and the Deployed Files toggle use `BaseButton` for keyboard focus and activation, with `aria-expanded` and `MotionReveal` clipped height reveal on Deployed Files.
- **Title bar, sidebar, and bottom status bar (`caption.rs`, `sidebar.rs`, `status_bar.rs`):** The `48px` title bar displays the `20px` app icon, `Rainstaller` title, and custom `46×32` minimize/maximize/close caption controls (`caption.rs`). The sidebar defaults to `184px` (`sidebar_width` resizable across `80..320px` and persisted in `config.toml`, collapsing to a `48px` rail via the `Menu` toggle), pinning `Home` at the top and `Settings` at the bottom around a scrollable Games rail (`sidebar-games-scroll`, `overflow_y_scrollbar()`) with `enabled` counts and no version/update pill. A transparent status bar sits as the bottom footer inside the right content column (`pt(6px) pb(8px) px(16px)`, `gap(12px)`). Both ends use `h(20px)`, `px(8px)`, `rounded_full`, `12px` tabular pills: left shows the `v<ver>` pill (`1px stroke`, left-click opens What's New, right-click copies version) or swaps to the compact update pill (`accent` fill on `Available`/`Ready`, `stroke` outline with `accent 22%` progress fill while `Downloading`, right-click or `Shift+F10`/`Menu` opens a `View`/`Dismiss` context menu); right shows the catalog status pill (`6px` status dot or `10px` spinner, clickable to refresh).
- **Dialogs, toasts, tooltips, diagnostics, and recovery CTAs (`controls.rs`, `toasts.rs`, `action_dialog.rs`, `launch_options_dialog.rs`, `update_dialog.rs`, `diagnostics.rs`, `settings.rs`):** Confirm dialogs (`420px`) and wide dialogs (`620px` for updates and loadout import) share `controls::dialog_surface`/`dialog_title`/`dialog_body`/`dialog_footer` with a `20px` display title, `96px` minimum action width, Windows `[Primary, Cancel]` button order, `Tab` focus traps, and explicit `Enter`/`Esc` policies (`ActionDialogEnterBehavior`, `UpdateDialogEnterBehavior`). Notifications render in an isolated `ToastOverlay` entity (`toasts.rs`: opaque `flyout` surface, `380px` max width, up to 4 live toasts, hover pause with `2500ms` linger, `250ms` enter / `167ms` exit) so toast timers repaint independently of `RainstallerWindow`. `controls::switch` returns `BaseButton` so disabled controls, switches, and status/blocked pills (`Drifted`, `Missing files`, `Unlisted`, `Unsupported`, `Update app`, `Conflicts`) attach hover tooltips directly. In the inspector, `conflicts_banner` offers inspect and lock-aware `Disable` buttons and `requires_app_update` shows an update action driven by `AppUpdateStatus`. `FileLocked` adds `Open folder`, `GameRunning` names the blocking executable and PID, `Conflict` adds inspect and `Disable conflicting`, and `MissingDepsEnable` makes listed dependencies clickable with a catalog-guarded `Install & enable` action. Settings includes a `Diagnostics` card between `About` and `Keyboard shortcuts` whose `Copy diagnostics` button formats an allowlisted `DiagnosticSnapshot` (app version, Windows build + `UBR` from `platform_win::current_os_version`, display, appearance, catalog source kind, per-game counts, and `last_error_log` presence, with sanitized fields and zero paths/URLs). Interior controls use `FontWeight::NORMAL` button and setting-row labels, a focus-hidden `11px` faint `/` hint inside the search field, `px(8) py(2)` `12px` keycaps, a `26px` Settings title, `68px` setting cards (`42px` inner rows), and an About card (`min_h(112px)`, `44px` icon, `24px` display title).
- **Mod list, sort, search, and caching (`mod_list.rs`, `state/mod.rs`):** `DerivedModCache` memoizes merged mod rows, filtered views, sort order `(ModSort, ModSortDir)`, and facet counts (`ModRoleFilter`, `ModStateFilter`) across renders and invalidates on catalog, game state, filter, sort, or search changes. Search splits queries on Unicode whitespace (`tokenize_search_query`/`matches_search_tokens`) and requires every token to match at least one `ModSearchKey` field (`name`, `summary`, `author`, `id`, `tags`). `resolve_mod_list_empty_state` gates `Installed` and `Updates` empty states when active facets narrow the list and offers a one-click filter reset. Keyboard navigation (`↑`/`↓`/`Home`/`End`/`PageUp`/`PageDown` or `F6` into `ModList`) sets `app.keyboard_nav_active` and renders a `p.accent` focus ring on the focused row; pointer interaction clears `keyboard_nav_active`. `Drifted` status pills include a tooltip explaining drift and repair.
- **Keyboard shortcuts (`state/shortcuts.rs`, `settings::keyboard_shortcut_rows`):**
  - `Ctrl+0` (`OpenHome`), `Ctrl+1–9` (`SelectGame1..9`), `F6` / `Shift+F6` (`FocusNextPane` / `FocusPrevPane`, bound in `"Rainstaller && !FlyoutMenu"` to cycle panes out of inputs across `[Sidebar, Search, ModList, Inspector?]` in Game, `[Sidebar, Home]` in Home, and `[Sidebar, Settings]` in Settings; blocked during modals, open menus, or overlay inspector), `/` (`QuickSearch`, scoped to `Rainstaller && !Input` and `WorkspaceView::Game`), `Ctrl+F` (`FocusSearch`), `Ctrl+V` (`PasteLoadout`, bound in `"Rainstaller && !Input && !FlyoutMenu"`, gated to `Home`/`Game`, opening the import dialog only on `RAIN1-` clipboards), `F5` (`PlayActiveGame` in Game view), `↑`/`↓` (`ModListUp`/`ModListDown`), `Home`/`End`/`PageUp`/`PageDown` (`ModListHome`/`ModListEnd`/`ModListPageUp`/`ModListPageDown`, focus-gated to the window root), `Space` (`ModListToggle`), `Enter` (`ModListInspect`), `Shift+F10` / `Menu` (`OpenContextMenu`, bound in `"Rainstaller && !Input && !FlyoutMenu"`, opening anchored `FlyoutMenu` overlays on the focused mod row, focused status-bar update pill, or focused Home game card and restoring focus on close), `Ctrl+R` (`RefreshCatalog`), `Ctrl+B` (`ToggleSidebar`), `Ctrl+,` (`OpenSettings`), `Esc` (`DismissOverlay`).
  - Settings' `Keyboard shortcuts` card renders from `settings::keyboard_shortcut_rows()`, unit-tested to stay synced with `state/shortcuts.rs`.
  - Unhandled shortcut resolutions and `Space`/`Enter` when a non-root control holds Tab focus call `cx.propagate()` so Tab-focused buttons and switches keep native activation.
  - All icon-only buttons and collapsed sidebar items set non-empty `accessibility_label` / `aria_label` attributes.

## 10. CI and releases

GitHub Actions runs on `windows-latest` for CI and `v*` tag releases:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p rainstaller-ui
```

Release builds use `[profile.release]` (`lto = true`, `opt-level = "z"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`), producing a `~14.0 MiB` `Rainstaller.exe`, write `target/release/Rainstaller.exe.sha256` (`<hex>  Rainstaller.exe\n`, UTF-8 without BOM), and publish both files to GitHub Releases. Tags containing `-` are marked as prereleases. Local builds also provide `[profile.quick]` (`inherits = "release"`, `lto = false`, `codegen-units = 16`, `strip = false`) for fast release-like UI smoke checks, alongside `[profile.dev]` (`debug = "line-tables-only"`) and `[profile.dev.package."*"]` (`opt-level = 2`, `debug = false`).

## Key Decisions

- **Cloudflare R2 over jsDelivr:** Avoids CDN cache purge lag, gives direct control over `ETag` and `Cache-Control` headers, and lets CI upload atomically to `dl.reir.in`.
- **Modular catalog build:** Storing `games/<gameId>/game.json` and `games/<gameId>/mods/<modId>.json` prevents PR merge conflicts while `scripts/build_catalog.py` validates schema, dependency graphs, and upstream hashes before compiling `dist/v2/catalog.json`.
- **GPUI + Fluent 2 UI:** Ships a single native executable without WebView2 or Electron, using `ShellPalette` tokens, custom Fluent 2 controls, and zero-bounce cubic-bezier motion across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes.
