# Rainstaller Product Specification (`v0.1.10`)

> Repository: `https://github.com/renreirin/Rainstaller`  
> Related docs: [DESIGN.md](DESIGN.md)

## 1. Purpose

Rainstaller installs, toggles, updates, and removes curated PC game mods (such as GTFO, R.E.P.O., and Lethal Company BepInEx packs) for a gaming group without manual downloads, zip extraction, or broken game folders.

Audience:

- Players who want one desktop app listing the mods for each game, with quick enable/disable switches that restore vanilla files cleanly.
- Catalog maintainers editing `renreirin/Rainstaller-catalog`, where games (`games/<gameId>/game.json`) and mods (`games/<gameId>/mods/<modId>.json`) compile into a schema v2 catalog on Cloudflare R2.

## 2. Principles

1. Native executable: single Windows binary (`Rainstaller.exe`) built with Rust 2024 and GPUI (`gpui-kit`). No WebView2 or Electron.
2. Direct and reversible: mods install straight into the game folder, while temp staging, disabled mods, and overwritten backups stay in `<GameDir>\.rainstaller\`. Nothing piles up in `%APPDATA%` or `%TEMP%`.
3. Windows 11 Fluent 2 UI: translucent surfaces across `Light`/`Dark` × `Mica`/`Mica Alt`/`Solid` (with Mica gated to Windows 11 22H2+), live Windows theme, accent color, and reduced-motion sync, and reduced-motion-aware transitions.
4. Clear errors and offline fallback: keeps the last valid catalog for offline use, scans Steam libraries across drives, and explains conflicts or missing executables in plain dialogs.

## 3. Scope (`v0.1.10`)

Included:

- Home dashboard (`Home` default view) showing game cards, enabled mod counts, a header `Import loadout` action, Accent `Play` buttons, and an attention banner for missing folders or pending updates.
- Offline co-op loadout sharing via compact `RAIN1-...` codes (no backend needed; `dl.reir.in` stays static R2): copy active catalog mods or import a code from the game header `Loadout` menu (collapsing into `...` below `840px`), right-click game menus, Home's `Import loadout` button, or global `Ctrl+V` from Home or any game view, inspect exact diff buckets and conflicts before applying, and optionally keep extra mods enabled.
- `Play` button on Home cards and game headers with per-game launch options (`Auto`, `Steam`, or `Direct` with optional Direct launch arguments), a right-click `Play` menu and `Launch options…` dialog, a first-run prompt when a game could launch either way, and launch status feedback with cooldown.
- Proactive running-game guardrail (`ERR_GAME_RUNNING`) that blocks mutating mod and loadout operations when a process is running from inside the game folder, naming the active executable and PID before touching files.
- One-click reversible vanilla switch (`Disable all` / `Restore (N)`) in the game header that stashes all enabled mods in reverse dependency order and restores the saved snapshot cleanly.
- Remote HTTPS catalog (`https://dl.reir.in/rainstaller/v2/catalog.json`, schema v2 on Cloudflare R2) with an offline copy (`%APPDATA%\Rainstaller\catalog-cache.json`), ETag revalidation, and an editable URL in Settings.
- Single-file and `.zip` archive installs with `archiveRoot`, `stripComponents`, `exclude` globs, ordered mirror fallback (`urls[]`), mandatory `sizeBytes` + SHA-256 verification, and automatic removal of root-level Thunderstore metadata.
- Topological dependency install order, confirmation dialogs before cascading disable or uninstall, declared conflict blocks (`conflicts[]` / `ERR_MOD_CONFLICT`), `recommends[]` display in the inspector, and `minAppVersion` app-update guards.
- Direct install and toggle lifecycle: install with speed/ETA progress and cancel, same-volume enable/disable, backup and restore of overwritten files, config preservation (`BepInEx/config/**` and `preservePaths`) with quick `Open config folder` access and safe `Open` / `Show in Explorer` buttons on preserved files in the inspector, Update and cancellable per-game Update All with atomic update-time dependency resolution and per-game operation locking, clean uninstall (with opt-in removal of modified configs), fast drift detection, SHA-256 verification, and repair (including recovery of preserved configs deleted while disabled).
- Responsive Fluent 2 UI: persisted mod-list `Sort` (`Default`, `Name`, `Status`, `Size`, ascending or descending), multi-word cross-field search across name, summary, author, ID, and tags, static `Filter` trigger with a left-side `Clear filters` button and `Type`/`State` facets (live cross-facet counts), narrow-viewport focus-trapped overlay inspector with keyboard-focusable dependency, recommendation, conflict, and Deployed Files (`MotionReveal`) controls, animated `FlyoutMenu` dropdown and context menus (mod rows, sidebar games, Home cards, Play button, status bar), Fluent 2 workspace transitions, staggered Home cards, and hover/swap icon micro-motion, hover tooltips explaining disabled controls and blocked status pills, and direct recovery actions in the inspector and `GameRunning`/`FileLocked`/`Conflict`/`MissingDepsEnable` dialogs.
- Steam auto-detection across drives (`SteamPath` registry key, `libraryfolders.vdf`, `appmanifest_<appId>.acf`), executable checks, manual overrides, open-in-Explorer, reset-to-detected, and deleted-folder recovery (unblocked folder switch/reset with orphaned record cleanup).
- Keyboard-first navigation (`Ctrl+0`, `Ctrl+1–9`, `F6`/`Shift+F6` pane focus cycling, `/` or `Ctrl+F`, `Ctrl+V` loadout paste, `F5`, `↑`/`↓`, focus-gated `Home`/`End`/`PgUp`/`PgDn`, `Space`, `Enter`, `Shift+F10`/`Menu` context menus, `Ctrl+R`, `Ctrl+B`, `Ctrl+,`, `Esc`), overlay and modal dialog focus traps with full `Tab`/`Enter`/`Space`/`Esc` handling, mod-list keyboard focus ring, resizable sidebar with aligned `enabled` counts, and a synced Keyboard shortcuts reference card in Settings.
- Multi-DPI Win32 `WINDOWPLACEMENT` persistence across monitors and maximized states, persisted sidebar width, collapsed state, and appearance preferences (`System`/`Light`/`Dark` theme, `Mica`/`Mica Alt` on Windows 11 22H2+ build `>= 22621` with `Solid` fallback, animations respecting Windows reduced motion), live sync with Windows theme, accent color, and reduced-motion changes, native error dialogs with `%LOCALAPPDATA%\Rainstaller\last-error.log` for fatal startup or panic errors, and a telemetry-free Settings → Diagnostics clipboard export.
- Hands-free background self-updater for `renreirin/Rainstaller` stable GitHub Releases: ETag-throttled startup checks, optional background pre-download with 3× SHA-256 verification, detached swap-and-relaunch with `--updated`, a What's New dialog with formatted release notes, and Settings → Updates controls.
- Compact bottom status bar inside the content area showing the version / What's New pill (right-click to copy version), live update pill (right-click or `Shift+F10` for `View` / `Dismiss`), and clickable catalog connection status (`Online`, `Offline copy`, `Saved copy`, `Syncing…`).

Deferred: launcher/game patches (PrismLauncher, Steam), `minecraft-prism` install strategy, and multiple saved catalog presets.

Out of scope: public mod marketplace browsing (Thunderstore, Nexus Mods, Modrinth), drag-and-drop imports, and named modpack profiles.

## 4. User journeys

- **First-time install:** Launch Rainstaller to land on `Home`, pick a game card or sidebar entry, and click Install on a mod. Declared conflicts or `minAppVersion` mismatches block install/enable before touching game files. Dependencies stage first inside `<GameDir>\.rainstaller\tmp\`, size and SHA-256 are verified, files commit to the game folder, temp staging deletes, and the mods switch ON. Click `Play` to launch the game.
- **Sharing a co-op loadout:** One player enables the group's mods for a game and opens `Loadout` → `Copy loadout` in the game header (or right-clicks the game) to copy a `RAIN1-...` code. Friends press `Ctrl+V` from Home or any game view (or open `Import loadout`), review what will be installed, updated, enabled, or disabled (with an option to keep extra mods), and apply in one step.
- **Playing vanilla:** Click `Disable all` in the game header (or toggle an individual mod or framework OFF). Rainstaller stashes managed files in `<GameDir>\.rainstaller\disabled\`, restores backed-up originals, keeps user-edited configs intact, and saves a snapshot of what was enabled. Click `Restore (N)` (or toggle mods back ON) to move the files back without re-downloading.
- **Updating mods:** Sidebar badges show pending updates per game. Update All downloads and verifies new versions before replacing active copies while keeping enabled/disabled states and modified configs.
- **Inspecting, repairing, uninstalling:** Click a row to open the inspector to review metadata, dependencies, and deployed files, verify integrity, repair drift (such as after Steam file verification), or uninstall.
- **Updating Rainstaller and checking status:** On launch, Rainstaller checks GitHub Releases quietly in the background (respecting Settings → Updates), pre-downloads and verifies the next release, and surfaces a compact update pill in the bottom status bar. Click the pill to review release notes and restart; after swapping, Rainstaller opens What's New automatically (re-openable anytime by clicking the `v0.1.10` pill, or right-click to copy the version). Click the right-hand catalog status pill anytime to refresh the catalog.

## 5. Success criteria

- Installing, disabling, re-enabling, updating, and uninstalling a dependency chain leaves zero orphaned files and restores backed-up originals byte-for-byte.
- `<GameDir>\.rainstaller\tmp\` has no leftover files and is removed when empty after success, hash mismatch, or cancellation.
- Steam detection finds games on secondary drives without manual browsing.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --release -p rainstaller-ui` pass on Windows.
