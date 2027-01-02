<div align="center">

<img src="docs/appicon.png" alt="Rainstaller icon" width="84" />

# Rainstaller

Windows desktop mod installer for curated remote JSON catalogs.

[![Release](https://img.shields.io/github/v/release/renreirin/Rainstaller)](https://github.com/renreirin/Rainstaller/releases/latest)
[![CI](https://github.com/renreirin/Rainstaller/actions/workflows/ci.yml/badge.svg)](https://github.com/renreirin/Rainstaller/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/platform-Windows-0078D4)](#requirements)
[![Rust](https://img.shields.io/badge/rust-2024-DEA584)](Cargo.toml)

[Download](https://github.com/renreirin/Rainstaller/releases/latest) · [Design](docs/DESIGN.md) · [Product Spec](docs/PRODUCT.md) · [Build](#build-from-source)

</div>

Rainstaller installs, toggles, updates, and removes PC game mods from a remote HTTPS JSON catalog. It is built in Rust 2024 with GPUI (`gpui-kit`) and ships as a single native Windows executable with no WebView2 or Electron runtime.

Mods install directly into the game folder. Toggling a mod off moves its files into `<game>/.rainstaller/disabled/` on the same volume, so switching between modded and vanilla is a local rename.

## Screenshots

![Rainstaller Home dashboard](docs/screenshots/home.png)

![Rainstaller game mod list](docs/screenshots/game-mods.png)

## Install

Download `Rainstaller.exe` and `Rainstaller.exe.sha256` from [Releases](https://github.com/renreirin/Rainstaller/releases/latest), optionally check the hash, and run the exe.

```powershell
(Get-FileHash -Algorithm SHA256 .\Rainstaller.exe).Hash.ToLower()
Get-Content .\Rainstaller.exe.sha256
```

### Requirements

- Windows 10 or 11 (x64) with a DirectX-capable GPU driver.
- No WebView2 runtime or installer wizard needed.

## Features

- Opens to a `Home` dashboard with game cards, enabled mod counts, an `Import loadout` action in the header, and an attention banner for missing folders or pending updates.
- Shares co-op mod lists offline using compact `RAIN1-...` loadout codes. Open `Loadout` in the game header (or `...` on narrow windows), right-click a game, click `Import loadout` on Home, or press `Ctrl+V` from Home or any game view with a `RAIN1-...` code on the clipboard to preview exact installs/updates/enables/disables and optionally keep extra mods enabled.
- Launches installed games with per-game launch options (`Auto`, `Steam`, or `Direct` with optional Direct launch arguments). Right-click `Play` or open `Launch options…` from the game menu to pick a mode; on first run, games that could launch either way prompt for a choice.
- Blocks mutating mod and loadout operations when the target game is already running (`ERR_GAME_RUNNING`), naming the active process before touching game files.
- One-click reversible vanilla switch: `Disable all` stashes every enabled mod in dependency order and remembers the snapshot; `Restore (N)` re-enables that set cleanly.
- Fetches a schema v2 JSON catalog over HTTPS from Cloudflare R2, saves a local copy for offline use, and revalidates with `ETag` / `If-None-Match`. Default URL: `https://dl.reir.in/rainstaller/v2/catalog.json` (editable in Settings).
- Installs single-file entries (`file`) and `.zip` archives (`archive`) with `archiveRoot`/`stripComponents` filtering, `exclude` globs, ordered mirror fallback (`urls[]`), mandatory `sizeBytes` + SHA-256 verification, and automatic removal of root-level Thunderstore metadata (`manifest.json`, `icon.png`, `readme.md`, `changelog.md`, `license*`).
- Resolves dependencies topologically on install and prompts before cascading enable, disable, or uninstall.
- Stages downloads and extracts in `<game>/.rainstaller/tmp/<op-id>/`, removes temp folders on exit/error/cancel (and prunes empty `<game>/.rainstaller/tmp/` on cleanup and reconcile), moves disabled files to `<game>/.rainstaller/disabled/<mod-id>/`, and backs up overwritten originals in `<game>/.rainstaller/backups/`.
- Blocks cross-mod file collisions and declared mod conflicts (`conflicts[]`) before committing, guards entries with `minAppVersion` until the app updates, and warns when deploying a `framework` mod over an unmanaged `BepInEx/` directory.
- Keeps user-modified files matching `BepInEx/config/**` or `preservePaths` across disable and update (uninstall keeps them unless you opt in), with quick `Open config folder` access in the game header and menus plus safe `Open` and `Show in Explorer` buttons on preserved files in the inspector.
- Supports Update, cancellable per-game Update All with atomic update-time dependency resolution, drift detection on game open, deep SHA-256 verification, and repair (including recovery of preserved configs deleted while disabled).
- Sorts and searches mod lists with persisted `Sort` options (`Default`, `Name`, `Status`, `Size`, ascending or descending), multi-word cross-field search across name, summary, author, ID, and tags, a static `Filter` trigger with `Type`/`State` facets (live cross-facet counts) and a left-side `Clear filters` button that preserves sort order.
- Provides right-click and `Shift+F10` / `Menu` keyboard context menus on mod rows, Home game cards, and the status-bar update pill, `F6` / `Shift+F6` pane focus cycling, animated Fluent 2 dropdown menus, a slide-over inspector below `860px` with keyboard-focusable dependency, recommendation, conflict, and Deployed Files (`MotionReveal`) controls, focus-trapped overlays and dialogs, Fluent 2 transitions and icon micro-motion following Windows reduced-motion settings, hover tooltips explaining disabled controls and blocked status pills, and direct recovery actions in conflict, missing-dependency, and locked-file dialogs.
- Detects Steam libraries across drives (`SteamPath` registry key, `libraryfolders.vdf`, `appmanifest_<appId>.acf`), with manual overrides and open-in-Explorer. Switching or resetting a deleted game folder clears orphaned mod records instead of deadlocking.
- Restores window position, size, and maximized state across multi-monitor and mixed-DPI setups via Win32 `WINDOWPLACEMENT`, remembers sidebar width, collapsed state, theme (`System`, `Light`, `Dark`), Windows 11 backdrop (`Mica` / `Mica Alt` on Windows 11 22H2+ build `>= 22621`, `Solid` fallback), and animation preferences, and syncs live Windows theme, accent color, and reduced-motion changes.
- Surfaces fatal startup or panic errors in a native error dialog with a capped `%LOCALAPPDATA%\Rainstaller\last-error.log` and includes a telemetry-free `Diagnostics` card in Settings to copy app, OS, display, and library counts (no file paths or URLs) for bug reports.
- Automatic background updates check `renreirin/Rainstaller` stable GitHub Releases using `ETag` revalidation, pre-download and triple-verify `Rainstaller.exe.sha256`, swap via a hidden detached script, and show a What's New dialog after relaunching (all toggles configurable in Settings → Updates).
- Compact bottom status bar in the content area: click the version pill (`v0.1.10`) to open What's New or right-click to copy the version; click the update pill to review or restart (right-click or press `Shift+F10` for `View` / `Dismiss`); click the right-hand catalog status pill (`Online` / `Offline copy` / `Saved copy`) to refresh the catalog.

## Storage layout

```text
%APPDATA%\Rainstaller\
├── config.toml           # theme, backdrop_mode, animations, sidebar_collapsed, sidebar_width, window_bounds, mod_sort/dir, game_launch_options, updater prefs, catalog_url, game_folders
├── catalog-cache.json    # validated offline catalog copy + ETag metadata
└── state.json            # installed mod manifests, enabled flags, vanilla_snapshot, backup index

%LOCALAPPDATA%\Rainstaller\
├── last-error.log        # last fatal startup or panic error (overwrite-capped at 4 KiB)
└── updates\
    ├── state.json            # updater ETag, last-check timestamps, cached release notes, pending/applied update metadata
    └── Rainstaller-<ver>.exe # pre-downloaded update verified before swap

<GameDir>\.rainstaller\
├── tmp\<op-id>\          # per-op staging (removed on exit/error/cancel; empty tmp\ pruned)
├── disabled\<mod-id>\    # files moved out when toggled off
└── backups\              # original game files overwritten on deploy
```

Catalog, mod download, redirect, and self-update requests require `https://` (max 10 redirects). Catalog responses cap at 16 MiB, release JSON at 4 MiB, and checksum files at 4 KiB.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+0` | Go to Home |
| `Ctrl+1–9` | Switch to game by sidebar order |
| `F6` / `Shift+F6` | Cycle focus between panes |
| `/` or `Ctrl+F` | Focus mod search (`/` in Game view) |
| `Ctrl+V` | Paste `RAIN1-...` co-op loadout (from Home or Game view) |
| `F5` | Launch active game |
| `↑` / `↓` | Navigate mod list |
| `Home` / `End` | Jump to first or last mod in the focused mod list |
| `PgUp` / `PgDn` | Page through the focused mod list |
| `Space` | Toggle or install focused mod |
| `Enter` | Inspect focused mod |
| `Shift+F10` / `Menu` | Open context menu on focused mod, game card, or update pill |
| `Ctrl+R` | Refresh catalog |
| `Ctrl+B` | Toggle sidebar |
| `Ctrl+,` | Open Settings |
| `Esc` | Dismiss active dialog, inspector, or Settings |

## Catalog format

Full schema v2 validation rules and Cloudflare R2 hosting layout live in [docs/DESIGN.md](docs/DESIGN.md#5-catalog-schema-schemaversion-2).

## Current limitations (`v0.1.10`)

- Windows 10/11 only at runtime.
- No public mod marketplace browsing (Thunderstore, Nexus Mods, Modrinth), local drag-and-drop imports, or named modpack profiles (co-op sharing uses `RAIN1-...` codes against the active catalog).
- Self-updater skips drafts and prereleases.
- No license file is committed yet.

## Build from source

Requires Rust stable (edition 2024) on Windows x64 with MSVC build tools and the Windows SDK (`rc.exe` for `winresource`).

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p rainstaller-ui
```

For faster local release-like UI smoke checks, use `cargo build --profile quick -p rainstaller-ui`.

Pushing a `v*` tag triggers [.github/workflows/release.yml](.github/workflows/release.yml) on `windows-latest`, which runs these checks, writes `target/release/Rainstaller.exe.sha256`, and publishes both assets to GitHub Releases. Tags containing `-` are marked as prereleases.

## Project layout

```text
Cargo.toml                    # Rust workspace, dev, quick, and release profiles
crates/
├── rainstaller-core/         # async core library (AppError, Tokio, direct deploy, updater)
└── rainstaller-ui/           # native GPUI app (gpui-kit, winresource icon/metadata build.rs)
docs/
├── DESIGN.md                 # architecture, mod lifecycle, and Windows Fluent 2 UI tokens
├── PRODUCT.md                # v0.1.10 scope and user journeys
├── appicon.png               # icon rendered above
└── screenshots/              # Home dashboard and game mod list screenshots
```
