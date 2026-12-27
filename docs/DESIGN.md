# Rainstaller Design and Architecture

> Version: `v0.1.2`  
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

Out of scope for `v0.1.2`: launcher patches (PrismLauncher, Steam), `minecraft-prism` install strategy, public mod marketplace browsing (Thunderstore, Nexus Mods, Modrinth), drag-and-drop imports, modpack profiles, and non-Windows runtime support.

## 2. Workspace layout

```text
Cargo.toml
crates/
├── rainstaller-core/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs          # CoreEngine facade and StageDir RAII helper
│       ├── error.rs        # thiserror AppError and Windows lock-error mapping
│       ├── config.rs       # atomic config.toml persistence (ConfigStore)
│       ├── catalog.rs      # HTTPS catalog fetch, ETag revalidation and offline copy, schema v2 DAG validation
│       ├── steam.rs        # SteamPath registry read, libraryfolders.vdf, appmanifest parser
│       ├── download.rs     # streaming HTTPS downloader, .part file, SHA-256, cancel
│       ├── extract.rs      # archive/file staging, zip-slip and metadata filtering
│       ├── state.rs        # state.json store, deployed manifests, backup index
│       ├── deploy.rs       # DeployEngine (install, enable, disable, update, uninstall, repair)
│       ├── reconcile.rs    # fast drift check and deep SHA-256 verification
│       ├── updater.rs      # GitHub Releases check and SHA-256 verified Windows swap
│       └── platform.rs     # Explorer open, Steam registry read, hidden cmd launcher
└── rainstaller-ui/
    ├── Cargo.toml          # [[bin]] name = "Rainstaller", winresource build dep
    ├── build.rs            # embeds icon.ico and version metadata via winresource
    ├── assets/appicon-64.png # top-bar and Settings About icon
    ├── assets/icon.ico     # squircle Snowberry White + mint-teal geometric icon (16–256px)
    └── src/
        ├── main.rs         # GPUI entry, bundled icons, transparent root plugin
        ├── bridge.rs       # shared Tokio runtime and async-channel CoreEvent forwarder
        ├── state.rs        # AppModel, OpsModel, AppUpdateState, actions, formatters
        ├── theme.rs        # DWM backdrop, Win11 accent lookup, ShellPalette, motion timings
        ├── window.rs       # RainstallerWindow, CoreEvent dispatch, async command handlers
        ├── sidebar.rs      # game nav rail, counts, active-op pill, Settings, version
        ├── game_header.rs  # game title, folder chip, Refresh, Update All
        ├── mod_toolbar.rs  # segmented filter (All / Installed / Updates) and search
        ├── mod_list.rs     # grouped mod cards, inline progress, toggle switch, actions
        ├── inspector.rs    # mod details, dependencies, deployed files, verify/repair/uninstall
        ├── action_dialog.rs # confirm dialogs (cascade, conflicts, missing deps, folder switch)
        └── settings.rs     # Appearance, Game Folders, Catalog Source, About & updater
```

## 3. Core rules and concurrency

- Both crates use Rust `edition = "2024"`.
- `rainstaller-core` defines `AppError` with `thiserror::Error` and does not depend on `anyhow`. `anyhow` stays at the `rainstaller-ui` binary edge.
- Blocking `std::fs`, `zip`, `sha2`, and Win32 calls run inside `tokio::task::spawn_blocking`.
- `tokio_util::sync::CancellationToken` threads through async awaits (`tokio::select! { biased; ... }`) and blocking loops (checked per chunk and archive entry).
- `bridge.rs` hosts one multi-threaded Tokio runtime and forwards `CoreEvent` variants (`DownloadProgress`, `AppUpdateProgress`, `ModOp`, `StateChanged`, `CatalogSource`) to GPUI over `async-channel`.

## 4. Storage layout

Only metadata sits in `%APPDATA%\Rainstaller\`:

```text
%APPDATA%\Rainstaller\
├── config.toml          # schema_version = 1, theme, animations, catalog_url, game_folders
├── catalog-cache.json   # last validated catalog + ETag metadata
└── state.json           # installed mod manifests, enabled flags, backup index
```

Staging, disabled mods, and backups stay inside the game directory:

```text
<GameDir>\.rainstaller\
├── tmp\<op-id>\         # per-op download/extract staging (removed by StageDir Drop + cleanup)
├── disabled\<mod-id>\   # managed files moved out while a mod is disabled
└── backups\             # original game files overwritten on deploy
```

Same-volume placement lets installs and toggles rename files directly instead of copying across drives or leaving archives in `%APPDATA%` or `%TEMP%`.

## 5. Catalog schema (`schemaVersion: 2`)

Default URL: `https://dl.reir.in/rainstaller/v2/catalog.json` (served from Cloudflare R2; legacy jsDelivr URL auto-migrates on config load).

`catalog_url` lives in `config.toml` and can be edited or reset in Settings. Normal fetches send `If-None-Match` with the saved `ETag`; manual refresh requests a fresh copy. On network failure, `CatalogClient` falls back to `catalog-cache.json` and emits `CatalogSource::Cache`. Old `schemaVersion: 1` caches are automatically discarded.

Validation rules:

- `schemaVersion` must equal `2` (higher values return `ERR_SCHEMA_UNSUPPORTED`).
- Optional `minAppVersion` (SemVer 2.0): catalog-level mismatch returns `ERR_SCHEMA_UNSUPPORTED`; per-mod mismatch sets `requires_app_update = true` and blocks install/enable/update.
- Every `mod.gameId` must match a declared `game.id`.
- `mod.requires`, `mod.conflicts`, and `mod.recommends` must be duplicate-free, non-self, same-game, and pairwise disjoint. `requires` must be acyclic (3-color DFS), and no mod's transitive `requires` closure may contain a conflicting pair.
- `download.urls` must be non-empty, unique, `https://` mirror URLs; `download.sizeBytes` (`> 0`) and lowercase 64-hex `download.sha256` are required. Downloads fall back across mirrors on retryable remote/integrity errors.
- `install.type` supports `"file"` and `"archive"`. Unknown types mark only that entry `unsupported_strategy = true`.
- Archive extraction filters to `archiveRoot` (when set), strips `stripComponents` leading segments, errors if either yields 0 staged files, and skips root-level Thunderstore metadata case-insensitively (`manifest.json`, `icon.png`, `readme.md`, `changelog.md`, `license`, `license.md`, `license.txt`).
- `targetName` is forbidden on `"archive"`; `archiveRoot` and `stripComponents` are forbidden on `"file"`.
- Update checks compare strings (`catalog.version != installed.version`) so non-SemVer versions and catalog rollbacks work.
- Installed mods removed from the remote catalog stay visible in the merged list so they can still be toggled or uninstalled.

## 6. Install and toggle lifecycle

Operations serialize per game and emit `CoreEvent::ModOp` and `CoreEvent::DownloadProgress`.

1. **Install:** Verify game executable exists, resolve dependencies topologically, download and verify SHA-256 into `StageDir`, extract and check path collisions, back up unowned existing files to `.rainstaller\backups\`, commit files, and write `state.json` atomically. Installing a `framework` mod over an unmanaged `BepInEx/` directory prompts a warning first.
2. **Config preservation:** Untracked runtime files (logs, generated configs) are never deleted. Tracked files matching `BepInEx/config/**` or `install.preservePaths` are hash-checked against the deployed manifest; user-modified files survive disable and update, and stay on uninstall unless `remove_modified_configs` is checked.
3. **Disable:** Check enabled dependents (`ERR_DEPENDENTS` unless `cascade`). Move managed files to `.rainstaller\disabled\<mod-id>\`, restore backed-up originals unclaimed by other enabled mods, prune empty directories, set `enabled = false`.
4. **Enable:** Check required dependencies (`ERR_MISSING_DEPS` unless `cascade`), check collisions, move files back from `.rainstaller\disabled\<mod-id>\` without overwriting user-modified preserved configs, set `enabled = true`.
5. **Update / Update All:** Stage the new version into `StageDir` before touching the installed copy so failed or cancelled downloads keep the working mod intact. Keep enabled/disabled state and modified configs.
6. **Uninstall:** Disable first if enabled (honoring dependents and `remove_modified_configs`), delete `.rainstaller\disabled\<mod-id>\`, remove the entry from `state.json`.
7. **Reconcile and repair:** Opening a game runs a fast existence and size check on non-preserved deployed files (`ModStatus::Drifted`). Deep verify hashes every tracked file. Repair restores from disabled storage or re-downloads when a catalog entry exists.
8. **Game folder switch:** `state.json` records `deployed_root` per game. Changing the folder while mods are enabled returns `ERR_ENABLED_MODS_EXIST` so the UI can offer disabling them in the old folder first.

## 7. Self-updater (`crates/rainstaller-core/src/updater.rs`)

- Queries `https://api.github.com/repos/renreirin/Rainstaller/releases/latest` (HTTPS enforced on initial URLs and up to 10 redirects).
- Skips drafts and prereleases; requires both `Rainstaller.exe` and `Rainstaller.exe.sha256` assets; compares tags with `semver::Version` (optional leading `v`/`V`).
- Caps release JSON at 4 MiB and checksum files at 4 KiB.
- Stages the download in `<exe_dir>\.rainstaller-update-<pid>-<counter>\` so `move /Y` stays on the same volume and fails fast if the directory is read-only.
- Uses `Downloader` for strict SHA-256 verification before writing `rainstaller-swap.cmd`.
- Runs `cmd.exe /C <script>` detached with `CREATE_NO_WINDOW` and null stdio. The script waits for the current PID, retries `move /Y`, relaunches with the target directory as CWD, deletes itself, and removes the stage directory.
- UI blocks updates while any mod operation is active and calls `cx.quit()` once the swap script starts.

## 8. Structured errors

`AppError::code(&self)` returns stable codes mapped to dialogs in `action_dialog.rs`:

`ERR_CANCELLED`, `ERR_VALIDATION`, `ERR_SCHEMA_UNSUPPORTED`, `ERR_NOT_FOUND`, `ERR_BUSY`, `ERR_CONFLICT`, `ERR_MOD_CONFLICT`, `ERR_DEPENDENTS`, `ERR_MISSING_DEPS`, `ERR_ENABLED_MODS_EXIST`, `ERR_GAME_EXE_MISSING`, `ERR_SHA256_MISMATCH`, `ERR_UNSAFE_ENTRY`, `ERR_FILE_LOCKED` (Windows sharing violations 32/33), `ERR_NETWORK`, `ERR_ARCHIVE`, `ERR_IO`, `ERR_TASK_JOIN`.

## 9. Windows packaging and visual design

### 9.1 Binary, icon, and manifest

- `crates/rainstaller-ui/Cargo.toml` sets `[[bin]] name = "Rainstaller"`, outputting `target/release/Rainstaller.exe`.
- `crates/rainstaller-ui/build.rs` uses `winresource` on Windows to embed `assets/icon.ico` (squircle Snowberry White and mint-teal raindrop-arrow, 16–256px) plus `ProductName`, `FileDescription`, `CompanyName`, `OriginalFilename`, and `InternalName`.
- `gpui` embeds the Windows manifest declaring `Common-Controls` v6, `asInvoker`, Windows 10/11 compatibility, `PerMonitorV2` DPI awareness, and `SegmentHeap`. `build.rs` omits a custom manifest to avoid a duplicate `RT_MANIFEST` (ID 24/1) linker error.
- Window defaults: title `Rainstaller`, initial size `1160 × 760`, minimum `920 × 620`. `WS_SYSMENU` is stripped so GPUI's `TitleBar` renders without duplicate Win32 caption buttons, with rounded corners requested via `DWMWCP_ROUND`.

### 9.2 Backdrop, theme, and accent

`TransparentRootSurface` clears `gpui-kit`'s opaque root background on frame 0 so native Windows 11 DWM backdrop materials show through.

| Mode | Enum | Win32 backdrop |
| :--- | :--- | :--- |
| Mica (default) | `BackdropMode::Mica` | `DWMSBT_MAINWINDOW` |
| Mica Alt | `BackdropMode::MicaAlt` | `DWMSBT_TABBEDWINDOW` |
| Solid | `BackdropMode::Solid` | `DWMSBT_NONE` |

If DWM rejects the backdrop call (Windows 10 or invalid HWND), `apply_windows_backdrop` falls back to `BackdropMode::Solid` and Settings shows the fallback notice.

Theme follows Windows (`System`) by default with `Light` and `Dark` overrides. Accent color comes from `UISettings::GetColorValue` (`AccentLight2` in dark mode, `AccentDark1` in light mode), falling back to clamped `DwmGetColorizationColor`, then `#4cc2ff` (dark) or `#0067c0` (light).

### 9.3 `ShellPalette` tokens (`crates/rainstaller-ui/src/theme.rs`)

| Token | Dark (Mica) | Light (Mica) | Solid dark / light | Role |
| :--- | :--- | :--- | :--- | :--- |
| `chrome_bg` | transparent | transparent | `#202020` / `#f3f3f3` | Title bar and sidebar |
| `sheet_bg` | `#ffffff09` | `#ffffff80` | `#27272a` / `#f8f8fa` | Elevated content sheet |
| `sheet_border` | `#ffffff12` | `#00000013` | same | Sheet edge hairline |
| `surface_card` | `#ffffff0f` | `#ffffffc7` | `#2e2e32` / `#ffffff` | Grouped mod and settings cards |
| `card_border` | `#ffffff12` | `#00000013` | same | Card border |
| `divider` | `#ffffff0d` | `#0000000d` | same | Inner row hairline |
| `surface_subtle` | `#ffffff0f` | `#00000008` | same | Icon tiles, folder chip, wells |
| `row_hover_bg` | `#ffffff0c` | `#0000000a` | same | Row hover tint |
| `row_selected_bg` | `#ffffff14` | `#0000000f` | same | Selected mod row |
| `row_selected_border` | `#ffffff1f` | `#00000024` | same | Selected mod border |
| `active_nav_bg` | `#ffffff0f` | `#0000000f` | same | Active sidebar pill |
| `accent_soft_bg` | accent 14% | accent 11% | same | Soft accent tile wash |

Semantic badges and banners:

| Role | Dark fg / bg | Light fg / bg |
| :--- | :--- | :--- |
| Neutral | `#d0d4dc` / `#ffffff12` | `#3f444e` / `#0000000d` |
| Success | `#6cc070` / `#6cc07020` | `#16794c` / `#16794c16` |
| Warning | `#e5b567` / `#e5b5671c` | `#8a5300` / `#8a530016` |
| Danger | `#e88388` / `#e883881e` | `#b92b27` / `#b92b2716` |

### 9.4 Radii and motion

Radii: `RADIUS_CARD = 12px`, `RADIUS_BANNER = 10px`, `RADIUS_PILL = 8px`.

Motion stays ease-out with no bounce: `MOTION_FAST_MS = 120`, `MOTION_SPRING_MS = 140`, `MOTION_NORMAL_MS = 150`, `MOTION_SLOW_MS = 160`. Transitions pause when `config.animations` is `false` or Windows reports client-area animations off (`SPI_GETCLIENTAREAANIMATION`).

### 9.5 Keyboard shortcuts

Registered in `state::bind_app_keys`: `Ctrl+R` (refresh catalog), `Ctrl+,` (open Settings), `/` or `Ctrl+F` (focus search), `Ctrl+B` (toggle sidebar), `Esc` (dismiss dialog or inspector).

## 10. CI and releases

GitHub Actions runs on `windows-latest` for CI and `v*` tag releases:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p rainstaller-ui
```

Release builds write `target/release/Rainstaller.exe.sha256` (`<hex>  Rainstaller.exe\n`, UTF-8 without BOM) and publish both files to GitHub Releases. Tags containing `-` are marked as prereleases.
