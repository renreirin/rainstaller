# Rainstaller Agent Guide

## Crate layout

- `crates/rainstaller-core`: async engine (catalog, Steam detection, HTTPS downloads, archive extraction, deployment, reconciliation, self-updater). Uses `thiserror` `AppError`; never add `anyhow`. Run blocking `fs`, `zip`, `sha2`, and Win32 calls inside `tokio::task::spawn_blocking`. Thread `CancellationToken` through async and blocking loops.
- `crates/rainstaller-ui`: native Windows GPUI (`gpui-kit`) binary (`Rainstaller.exe`). `bridge.rs` owns the Tokio runtime and forwards `CoreEvent` via `async-channel`. Keep `anyhow` at the binary edge.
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

- Use `ShellPalette` (`crates/rainstaller-ui/src/theme.rs`) across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes; never hardcode raw surface colors in views.
- `chrome_bg` is transparent over `Mica`/`MicaAlt` and `window_bg` over `Solid`. Keep `layer`, `layer_strong`, and `control_face` translucent, `flyout` opaque, and tooltips shadow-free.
- Reuse Fluent helpers in `controls.rs` and `segmented.rs`.
- Radii: `4px` control/segment item, `5px` segment pill, `6px` card/segment track, `8px` surface, `13px` pill.
- Typography: `LABEL_WEIGHT = FontWeight::MEDIUM`, tabular digits (`tnum`). Keep segmented labels `FontWeight::NORMAL`.
- Motion: zero-bounce cubic-bezier (`167ms` `ease_out`, `250ms` `ease_move`); always respect `effective_reduce_motion`.
- Native `HWND` title: set both `titlebar.title = Some("Rainstaller".into())` in `crates/rainstaller-ui/src/main.rs` and `window.set_window_title("Rainstaller")` in `RainstallerWindow::new` (`window.rs`).

## Core lifecycle invariants (`v0.1.3`–`v0.1.4`)

- `CoreEngine::launch_game` (`platform::launch_game_sync_with`) validates exe containment inside `game_dir`, spawns the exe directly in `spawn_blocking` with `current_dir == game_dir`, falls back to `steam://rungameid/<appId>` only on spawn failure when a valid non-zero numeric Steam App ID exists, and returns `LaunchOutcome::{DirectExe, SteamFallback}`.
- `StageDir` cleanup/`Drop` and `reconcile_game` prune empty `<GameDir>/.rainstaller/tmp/`.
- `set_game_folder` and `reset_game_folder` return `ERR_ENABLED_MODS_EXIST` only when the old deployed folder still exists on disk; when deleted, they clear orphaned mod/backup records and return the cleared IDs. `disable_mod` and `uninstall_mod` also clean state when the folder is gone.
- `GameState.vanilla_snapshot` (`state.json`): `disable_all_mods` stashes enabled mods in reverse topological order and records the topological ID list (preserving an existing snapshot if none are enabled); `restore_vanilla_snapshot` expands transitive dependencies, enables installed disabled mods in topological order, and clears the snapshot. `install_mod`, `enable_mod`, `set_game_folder` (when changing/setting root), and `reset_game_folder` clear `vanilla_snapshot`; `uninstall_mod` and missing-folder `disable_mod` prune removed IDs.
- `config.toml` UI persistence (`schema_version = 1`, serde-default fields): persists `window_bounds`, `sidebar_collapsed`, and `backdrop_mode`. Startup validates saved bounds via `config::validate_window_bounds` against active display work areas (rejecting non-finite, undersized, or off-screen geometry); live bounds writes debounce (`400ms`), flush on close, and skip minimized/degenerate states (`theme::is_window_minimized` + `state::next_persisted_window_bounds`).

## Keyboard and accessibility rules (`v0.1.4`)

- `/` (`QuickSearch`) is bound in `"Rainstaller && !Input"` and gated to `WorkspaceView::Game` in `resolve_global_shortcut` (never hijacks Home or Settings).
- Mod-list focus ring and `Space`/`Enter` row actions require `app.keyboard_nav_active` (set by `↑`/`↓`, cleared on pointer interaction via `clear_keyboard_nav`).
- Unhandled shortcut dispatches and `Space`/`Enter` when a non-root control has Tab focus (`!self.focus_handle.is_focused(window)`) must call `cx.propagate()` so Tab-focused buttons and switches retain native activation.
- Every icon-only button or collapsed nav item must set a non-empty `accessibility_label` / `aria_label` (e.g. `sidebar_toggle_aria_label`, `"Home"`, `"Settings"`, `"Change game folder"`, `"Close inspector"`).
