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
- Shares co-op mod lists offline using compact `RAIN1-...` loadout codes. Open the `Loadout` menu in the game header (or `...` on narrow windows) or right-click a game to copy active mods or import a code, preview exact installs/updates/enables/disables, and optionally keep extra mods enabled. Home also has an `Import loadout` button.
- Launches installed games with the `Play` button directly via the executable, falling back to `steam://rungameid/<appId>` if direct launch fails and a Steam App ID is configured, with launch status feedback and cooldown.
- One-click reversible vanilla switch: `Disable all` stashes every enabled mod in dependency order and remembers the snapshot; `Restore (N)` re-enables that set cleanly.
- Fetches a schema v2 JSON catalog over HTTPS from Cloudflare R2, saves a local copy for offline use, and revalidates with `ETag` / `If-None-Match`. Default URL: `https://dl.reir.in/rainstaller/v2/catalog.json` (editable in Settings).
- Installs single-file entries (`file`) and `.zip` archives (`archive`) with `archiveRoot`/`stripComponents` filtering, `exclude` globs, ordered mirror fallback (`urls[]`), mandatory `sizeBytes` + SHA-256 verification, and automatic removal of root-level Thunderstore metadata (`manifest.json`, `icon.png`, `readme.md`, `changelog.md`, `license*`).
- Resolves dependencies topologically on install and prompts before cascading enable, disable, or uninstall.
- Stages downloads and extracts in `<game>/.rainstaller/tmp/<op-id>/`, removes temp folders on exit/error/cancel (and prunes empty `<game>/.rainstaller/tmp/` on cleanup and reconcile), moves disabled files to `<game>/.rainstaller/disabled/<mod-id>/`, and backs up overwritten originals in `<game>/.rainstaller/backups/`.
- Blocks cross-mod file collisions and declared mod conflicts (`conflicts[]`) before committing, guards entries with `minAppVersion` until the app updates, and warns when deploying a `framework` mod over an unmanaged `BepInEx/` directory.
- Keeps user-modified files matching `BepInEx/config/**` or `preservePaths` across disable and update. Uninstall keeps them unless you opt in.
- Supports Update, cancellable per-game Update All with atomic update-time dependency resolution, drift detection on game open, deep SHA-256 verification, and repair (including recovery of preserved configs deleted while disabled).
- Adds right-click context menus on mod rows, sidebar games, and Home cards, animated Fluent 2 dropdown menus, a static `Filter` trigger with a left-side `Clear filters` button and `Type`/`State` facets (live cross-facet counts), a slide-over inspector below `860px` with keyboard-focusable dependency, recommendation, conflict, and Deployed Files (`MotionReveal`) controls, focus-trapped overlays and dialogs with `Tab`/`Enter`/`Space`/`Esc` navigation, Fluent 2 workspace transitions, staggered Home cards, and hover/swap icon micro-motion that follow Windows reduced-motion settings, hover tooltips explaining disabled controls and blocked status pills, and direct recovery actions in the inspector and conflict, missing-dependency, and locked-file dialogs.
- Detects Steam libraries across drives (`SteamPath` registry key, `libraryfolders.vdf`, `appmanifest_<appId>.acf`), with manual overrides and open-in-Explorer. Switching or resetting a deleted game folder clears orphaned mod records instead of deadlocking.
- Remembers window position/size, sidebar width and collapsed state, theme (`System`, `Light`, `Dark`), Windows 11 backdrop (`Mica` / `Mica Alt` on Windows 11 22H2+ build `>= 22621`, `Solid` fallback), and animation preferences across restarts, while syncing live Windows theme, accent color, and reduced-motion changes.
- Automatic background updates check `renreirin/Rainstaller` stable GitHub Releases using `ETag` revalidation, pre-download and triple-verify `Rainstaller.exe.sha256`, swap via a hidden detached script, and show a What's New dialog after relaunching (all toggles configurable in Settings → Updates).
- Compact bottom status bar in the content area: click the version pill (`v0.1.9`) to open What's New or right-click to copy the version; click the update pill to review or restart (right-click for `View` / `Dismiss`); click the right-hand catalog status pill (`Online` / `Offline copy` / `Saved copy`) to refresh the catalog.

## Storage layout

```text
%APPDATA%\Rainstaller\
├── config.toml           # theme, backdrop_mode, animations, sidebar_collapsed, sidebar_width, window_bounds, updater prefs, catalog_url, game_folders
├── catalog-cache.json    # validated offline catalog copy + ETag metadata
└── state.json            # installed mod manifests, enabled flags, vanilla_snapshot, backup index

%LOCALAPPDATA%\Rainstaller\updates\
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
| `/` or `Ctrl+F` | Focus mod search (`/` in Game view) |
| `F5` | Launch active game |
| `↑` / `↓` | Navigate mod list |
| `Home` / `End` | Jump to first or last mod in the focused mod list |
| `PageUp` / `PageDown` | Page through the focused mod list |
| `Space` | Toggle or install focused mod |
| `Enter` | Inspect focused mod |
| `Ctrl+R` | Refresh catalog |
| `Ctrl+B` | Toggle sidebar |
| `Ctrl+,` | Open Settings |
| `Esc` | Dismiss active dialog, inspector, or Settings |

## Catalog format

Full schema v2 validation rules and Cloudflare R2 hosting layout live in [docs/DESIGN.md](docs/DESIGN.md#5-catalog-schema-schemaversion-2).

## Current limitations (`v0.1.9`)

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

Pushing a `v*` tag triggers [.github/workflows/release.yml](.github/workflows/release.yml) on `windows-latest`, which runs these checks, writes `target/release/Rainstaller.exe.sha256`, and publishes both assets to GitHub Releases. Tags containing `-` are marked as prereleases.

## Project layout

```text
Cargo.toml                    # Rust workspace, dev, and release profiles
crates/
├── rainstaller-core/         # async core library (AppError, Tokio, direct deploy, updater)
└── rainstaller-ui/           # native GPUI app (gpui-kit, winresource icon/metadata build.rs)
docs/
├── DESIGN.md                 # architecture, mod lifecycle, and Windows Fluent 2 UI tokens
├── PRODUCT.md                # v0.1.9 scope and user journeys
├── appicon.png               # icon rendered above
└── screenshots/              # Home dashboard and game mod list screenshots
```
