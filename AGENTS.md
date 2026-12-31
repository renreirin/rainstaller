# Rainstaller Agent Guide

## Crate layout

- `crates/rainstaller-core`: async engine (catalog, Steam detection, HTTPS downloads, archive extraction, deployment split across `deploy/` submodules `fs_ops`, `graph`, `install`, `loadout_apply`, `manage`, `update`, `tests`, reconciliation, self-updater). Uses `thiserror` `AppError`; never add `anyhow`. Run blocking `fs`, `zip`, `sha2`, and Win32 calls inside `tokio::task::spawn_blocking`. Thread `CancellationToken` through async and blocking loops.
- `crates/rainstaller-ui`: native Windows GPUI (`gpui-kit`) binary (`Rainstaller.exe`). `bridge.rs` owns the Tokio runtime and forwards `CoreEvent` via `async-channel`; `window.rs` delegates to `window/` submodules (`chrome`, `game_ops`, `loadout_ops`, `mod_ops`, `navigation`, `updater_ops`). Keep `anyhow` at the binary edge.
- Docs: `docs/PRODUCT.md` (scope), `docs/DESIGN.md` (architecture, tokens, key decisions).

## Verification

Run before finishing any code change:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For UI, `build.rs`, or release changes, also run:

```powershell
cargo build --release -p rainstaller-ui
```

## Catalog v2 invariants

- `schemaVersion` must equal `2`; default R2 URL is `https://dl.reir.in/rainstaller/v2/catalog.json`.
- HTTPS only for catalog, downloads, redirects (max 10), and self-updates. Cap catalog at 16 MiB, release JSON at 4 MiB, checksums at 4 KiB.
- `download.urls` must be non-empty, unique mirror URLs; `sizeBytes > 0` and lowercase 64-hex `sha256` are mandatory.
- `requires`, `conflicts`, and `recommends` must be duplicate-free, non-self, same-game, and pairwise disjoint. `requires` must be acyclic with no transitive conflicting pair.
- Enforce `minAppVersion` guards (`requires_app_update`) and symmetric `conflicts[]` checks (`ERR_MOD_CONFLICT`) on install, enable, and update.
- `archiveRoot`/`stripComponents` must leave >=1 staged file; strip root Thunderstore metadata case-insensitively.

## UI token and motion rules

- Use `ShellPalette` (`crates/rainstaller-ui/src/theme.rs`) across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes; never hardcode raw surface colors in views. Gate `Mica`/`MicaAlt` on Windows 11 22H2+ (`WIN11_22H2_BUILD = 22621` via `RtlGetVersion`), reset DWM frame margins to `0` on `Solid`, apply `WM_SETICON` icons via `apply_window_icons`, and keep live theme/accent/reduced-motion sync wired via `observe_window_appearance` and the `WM_SETTINGCHANGE`/`WM_DWMCOLORIZATIONCOLORCHANGED` subclass.
- `chrome_bg` is transparent over `Mica`/`MicaAlt` and `window_bg` over `Solid`. Keep `layer`, `layer_strong`, and `control_face` translucent, `flyout` opaque, and tooltips shadow-free.
- Reuse Fluent helpers in `controls.rs` and `segmented.rs`, including shared dialog chrome (`dialog_surface`/`dialog_title`/`dialog_body`/`dialog_footer`: `420px` confirm / `620px` wide, `20px` display title, Windows `[Primary, Cancel]` button order), `menu_button`/`menu_trigger`, `switch` (returning `BaseButton` for direct tooltips), and the isolated `ToastOverlay` entity (`toasts.rs`). Keep derived mod-list rows and counts memoized in `DerivedModCache` (`state.rs`). Re-apply `style_library_scrollbars` after `Theme::sync_base`.
- Use `menus.rs` (`FlyoutMenu`) instead of `PopupMenu`/`ContextMenuExt` for all dropdown, `Filter` flyout (`checked`/`meta`/`keep_open`), and context menus: opaque `flyout` fill, `1px` `stroke_strong` border, `8px` outer / `4px` item radii, `167ms` `ease_out` opacity fade on open, instant dismiss, and `"FlyoutMenu"` key context.
- Theme mappings (`theme.rs`): `theme.radius = RADIUS_CONTROL`, `theme.radius_lg = RADIUS_SURFACE`, `theme.colors.accent = palette.hover`, and `theme.colors.accent_foreground = palette.ink`.
- Radii: `4px` control/segment item, `5px` segment pill, `6px` card/segment track, `8px` surface, `13px` pill.
- Typography: `LABEL_WEIGHT = FontWeight::MEDIUM` for headings/titles, tabular digits (`tnum`). Keep button, segmented, and setting-row labels `FontWeight::NORMAL`.
- Motion: zero-bounce cubic-bezier (`167ms` `ease_out`, `250ms` `ease_move`); always respect `effective_reduce_motion`.
- Native `HWND` title: set both `titlebar.title = Some("Rainstaller".into())` in `crates/rainstaller-ui/src/main.rs` and `window.set_window_title("Rainstaller")` in `RainstallerWindow::new` (`window.rs`).

## Core lifecycle invariants (`v0.1.3`–`v0.1.8`)

- `CoreEngine::launch_game` (`platform::launch_game_sync_with`) validates exe containment inside `game_dir`, spawns the exe directly in `spawn_blocking` with `current_dir == game_dir`, falls back to `steam://rungameid/<appId>` only on spawn failure when a valid non-zero numeric Steam App ID exists, and returns `LaunchOutcome::{DirectExe, SteamFallback}`.
- `StageDir` cleanup/`Drop` and `reconcile_game` prune empty `<GameDir>/.rainstaller/tmp/`.
- `set_game_folder` and `reset_game_folder` return `ERR_ENABLED_MODS_EXIST` only when the old deployed folder still exists on disk; when deleted, they clear orphaned mod/backup records and return the cleared IDs. `disable_mod` and `uninstall_mod` also clean state when the folder is gone.
- `GameState.vanilla_snapshot` (`state.json`): `disable_all_mods` stashes enabled mods in reverse topological order and records the topological ID list (preserving an existing snapshot if none are enabled); `restore_vanilla_snapshot` expands transitive dependencies, enables installed disabled mods in topological order, and clears the snapshot. `install_mod`, `enable_mod`, `apply_loadout`, `set_game_folder` (when changing/setting root), and `reset_game_folder` clear `vanilla_snapshot`; `uninstall_mod` and missing-folder `disable_mod` prune removed IDs.
- `config.toml` UI persistence (`schema_version = 1`, serde-default fields): persists `window_bounds`, `sidebar_collapsed`, `sidebar_width` (`184px` default, clamped `80..=320px`), `backdrop_mode`, and updater preferences (`auto_check_updates`, `auto_download_updates`, `show_whats_new`, `dismissed_update_version`). Startup validates saved bounds via `config::validate_window_bounds` against active display work areas (rejecting non-finite, undersized, or off-screen geometry); live bounds writes debounce (`400ms`), flush on close, and skip minimized/degenerate states (`theme::is_window_minimized` + `state::next_persisted_window_bounds`).
- Updater lifecycle (`updater.rs`, `updater_state.rs`): user prefs live in `%APPDATA%\Rainstaller\config.toml`, while machine cache state (`etag`, `cached_release`, `last_check_unix`, `last_check_ok`, `announced_version`, `pending`, `applied`) and cached `Rainstaller-<ver>.exe` binaries live in `%LOCALAPPDATA%\Rainstaller\updates\state.json`. Auto-checks use `If-None-Match` ETag revalidation with a 6h cadence after success and 1h after failure (`is_auto_check_due`), and are gated off in debug builds unless `RAINSTALLER_AUTO_UPDATE=1` (`auto_update_enabled_for_build`). Updates verify SHA-256 three times (on background download, via `verify_cached_exe_strict` before install, and during `stage_verified_copy` into `<exe_dir>\.rainstaller-update-<pid>-<counter>\`), then launch `rainstaller-swap.cmd` which relaunches the swapped binary with `--updated`. `CoreEngine::get_cached_release_notes` supplies matching-version notes so `UpdateDialogMode::WhatsNew { applied, just_updated }` works both after `--updated` relaunch and on demand from the version pill.
- Co-op loadout sharing (`rainstaller-core::loadout`): encodes/decodes `RAIN1-...` codes using direct `base64` (URL-safe unpadded), `flate2` (raw deflate), and `crc32fast` (4-byte big-endian CRC32 prefix) with no extra crates, capping input at `128 KiB` (`MAX_ENCODED_CHARS`) and decompressed UTF-8 at `64 KiB` (`MAX_DECOMPRESSED_BYTES`) while rejecting trailing stream bytes. `plan_loadout` computes diff buckets (`install_and_enable`, `update_and_enable`, `enable`, `disable`, `already_matched`, `unknown_in_catalog`, `internal_conflicts`, `unsupported_targets`) honoring `keep_extra_mods` and blocks `can_apply()` on missing game, empty targets, conflicts, unsupported targets, or no-op plans. `CoreEngine::apply_loadout` re-checks target support flags and live conflicts under the game lock before disabling/mutating, disables conflicting/extra mods in reverse topological order, installs/updates/enables target mods topologically, and clears `vanilla_snapshot`. The UI tracks active game mutations with `OpsModel::begin_game_op`/`finish_game_op` and reports unmanaged `BepInEx/` notices via `PendingDialog::UnmanagedNotice`.
- Downloads, updates, and preserved configs: HTTP clients enforce 15s connect timeouts (`Downloader` adds a 30s read timeout), `PartGuard` is declared before opening `.part` so Windows closes the handle before drop deletes it, and mid-stream errors cancel and await the writer task before renaming. `DeployEngine::update_mod_locked` resolves missing/disabled dependencies atomically for enabled mods with rollback and file handoff (never backing up old-mod files as vanilla); `UpdateAllResult.cancelled` reports partial counts; `OpsModel` scopes `Update All` cancellation and `is_game_locked` per game. `reconcile_game`, `verify_mod_integrity`, `check_disabled_files`, `repair_mod`, `enable_mod`, `restore_vanilla_snapshot`, and disabled `update_mod_locked` detect and recover deleted-while-disabled preserved configs (`ModStatus::MissingPayload`) without touching intact sibling configs.

## Keyboard, status bar, and accessibility rules (`v0.1.4`–`v0.1.8`)

- `/` (`QuickSearch`) is bound in `"Rainstaller && !Input"` and gated to `WorkspaceView::Game` in `resolve_global_shortcut` (never hijacks Home or Settings).
- Mod-list focus ring and `Space`/`Enter` row actions require `app.keyboard_nav_active` (set by `↑`/`↓`, cleared on pointer interaction via `clear_keyboard_nav`).
- Unhandled shortcut dispatches and `Space`/`Enter` when a non-root control has Tab focus (`!self.focus_handle.is_focused(window)`) must call `cx.propagate()` so Tab-focused buttons and switches retain native activation.
- Every icon-only button or collapsed nav item must set a non-empty `accessibility_label` / `aria_label` (e.g. `sidebar_toggle_aria_label`, `"Home"`, `"Settings"`, `"Change game folder"`, `"Close inspector"`, and the `...` overflow button below `840px` `HEADER_COMPACT_WIDTH`).
- Overlay inspector, dialogs, and menus: below `860px` (`848px` enter / `872px` exit hysteresis), the inspector renders as a focus-trapped overlay drawer (`focus_trap("inspector-overlay-pane", ...)`, `resolve_overlay_focus_transition`) that gates mod-list keyboard nav and restores window root focus on close. Modal dialogs enforce `Tab` focus traps and explicit `Enter`/`Esc` policies (`ActionDialogEnterBehavior`, `UpdateDialogEnterBehavior`). Open `FlyoutMenu` overlays isolate keys under `"FlyoutMenu"` and auto-close on unmount, modal open, window deactivation, view/game switch, bounds change, and `Esc`. In `mod_list.rs`, `resolve_mod_list_empty_state` gates `Installed`/`Updates` empty states when `Type`/`State` facets narrow the list.
- Status bar (`status_bar.rs`): render as a transparent bottom footer inside the right content column (`h(20px)`, `rounded_full` pills) rather than spanning the sidebar; update pill right-click opens a `View`/`Dismiss` context menu. Keep the sidebar (`184px` default, resizable `80..320px`, `Menu` toggle) free of version/update pills and keep the `48px` title bar minimal (app icon, `Rainstaller`, and custom `46×32` caption controls in `caption.rs`). Use standard `controls::button` sizing for Home's `Import loadout` button.
