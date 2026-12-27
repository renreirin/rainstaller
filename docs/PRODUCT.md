# Rainstaller Product Specification (`v0.1.1`)

> Repository: `https://github.com/renreirin/Rainstaller`  
> Related docs: [DESIGN.md](DESIGN.md) · [catalog.example.json](catalog.example.json)

## 1. Purpose

Rainstaller installs, toggles, updates, and removes curated PC game mods (such as GTFO, R.E.P.O., and Lethal Company BepInEx packs) for a gaming group without manual downloads, zip extraction, or broken game folders.

Audience:

- Players who want one desktop app listing the mods for each game, with quick enable/disable switches that restore vanilla files cleanly.
- Catalog maintainers editing `renreirin/Rainstaller-catalog`, where games, Steam detection hints, dependencies, and install rules live in one JSON file.

## 2. Principles

1. Native executable: single Windows binary (`Rainstaller.exe`) built with Rust 2024 and GPUI (`gpui-kit`). No WebView2 or Electron.
2. Direct and reversible: mods install straight into the game folder, while temp staging, disabled mods, and overwritten backups stay in `<GameDir>\.rainstaller\`. Nothing piles up in `%APPDATA%` or `%TEMP%`.
3. Windows 11 Fluent UI: follows system light/dark mode, Windows accent color, and Mica backdrop.
4. Clear errors and offline fallback: keeps the last valid catalog for offline use, scans Steam libraries across drives, and explains conflicts or missing executables in plain dialogs.

## 3. Scope (`v0.1.1`)

Included:

- Remote HTTPS catalog (`https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json`) with an offline copy (`%APPDATA%\Rainstaller\catalog-cache.json`), ETag revalidation, and an editable URL in Settings.
- Single-file and `.zip` archive installs with `stripPrefix`, `exclude` globs, and automatic removal of root-level Thunderstore metadata.
- Topological dependency install order and confirmation dialogs before cascading disable or uninstall.
- Direct install and toggle lifecycle: install with speed/ETA progress and cancel, same-volume enable/disable, backup and restore of overwritten files, config preservation (`BepInEx/config/**` and `preservePaths`), Update and Update All, clean uninstall (with opt-in removal of modified configs), fast drift detection, SHA-256 verification, and repair.
- Steam auto-detection across drives (`SteamPath` registry key, `libraryfolders.vdf`, `appmanifest_<appId>.acf`), executable checks, manual overrides, open-in-Explorer, and reset-to-detected.
- Settings controls for theme (`System`, `Light`, `Dark`), backdrop (`Mica`, `Mica Alt`, `Solid`), and animations (honoring Windows reduced motion).
- Self-updater for `renreirin/Rainstaller` stable GitHub Releases with strict SHA-256 verification and detached swap-and-relaunch.

Deferred: launcher/game patches (PrismLauncher, Steam), `minecraft-prism` install strategy, and multiple saved catalog presets.

Out of scope: public mod marketplace browsing (Thunderstore, Nexus Mods, Modrinth), drag-and-drop imports, and named modpack profiles.

## 4. User journeys

- **First-time install:** Launch Rainstaller, pick a game in the sidebar, and click Install on a mod. Dependencies stage first inside `<GameDir>\.rainstaller\tmp\`, hashes are verified when provided, files commit to the game folder, temp staging deletes, and the mods switch ON.
- **Playing vanilla:** Toggle a mod or framework OFF. If active mods depend on it, Rainstaller asks before cascading. Managed files move to `<GameDir>\.rainstaller\disabled\`, backed-up originals return, and user-edited configs stay untouched. Toggling back ON moves the files back without re-downloading.
- **Updating mods:** Sidebar badges show pending updates per game. Update All downloads and verifies new versions before replacing active copies while keeping enabled/disabled states and modified configs.
- **Inspecting, repairing, uninstalling:** Click a row to open the inspector to review metadata, dependencies, and deployed files, verify integrity, repair drift (such as after Steam file verification), or uninstall.
- **Updating Rainstaller:** In Settings → About, click Check for updates, then Download & install when a newer stable release appears. Rainstaller downloads beside the running binary, checks `Rainstaller.exe.sha256`, launches the hidden swap script, quits, and relaunches.

## 5. Success criteria

- Installing, disabling, re-enabling, updating, and uninstalling a dependency chain leaves zero orphaned files and restores backed-up originals byte-for-byte.
- `<GameDir>\.rainstaller\tmp\` is empty after success, hash mismatch, or cancellation.
- Steam detection finds games on secondary drives without manual browsing.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --release -p rainstaller-ui` pass on Windows.
