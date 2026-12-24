# Rainstaller — Product Specification (`v0.1.0`)

> **Repository:** `https://github.com/renreirin/Rainstaller`  
> **Related Docs:** [docs/design.md](docs/design.md) · [DESIGN.md](DESIGN.md)

---

## 1. Product Vision

**Rainstaller** is a lightweight, modern minimalist Windows desktop mod installer for a gaming group. It turns installing, toggling, updating, and cleaning up curated PC game mods (such as **GTFO**, **R.E.P.O.**, and **Lethal Company** BepInEx mods) into a calm, 1-click experience — without browser downloads, manual zip extraction, or broken game folders.

### Target Audience
- **Players in the group:** Want to open one lightweight app, see the exact curated mods for tonight's game, install or toggle them on/off cleanly, and never worry about breaking their vanilla game install.
- **Catalog maintainer:** Wants a clean, well-structured JSON catalog hosted on `renreirin/Rainstaller-catalog` where games, Steam auto-detection, dependencies, and install rules are explicit and easy to maintain.

---

## 2. Core Principles

1. **Lightweight first:** Single native Windows executable (`Rainstaller.exe`, Wails v2 + Go + Svelte 5) reusing system WebView2 — fast startup, low idle memory, no Electron bloat.
2. **Reversible by default:** Every installed mod is staged in a local vault (`%APPDATA%\Rainstaller\vault\`), every deployed file is tracked in a manifest, and every overwritten game file is backed up automatically so toggling off or uninstalling restores the game cleanly.
3. **Calm & minimal:** Zero ads, zero marketplace clutter, zero dark-gaming-launcher noise. One click to switch games, one toggle to enable or disable a mod.
4. **Honest errors & offline resilience:** Cached catalog works offline, Steam libraries are detected across all drives, and missing game folders or mod conflicts explain themselves in plain English.

---

## 3. Scope — `v0.1.0` Release

### Included in `v0.1.0`
- **Curated Remote Catalog:** HTTPS catalog served via `https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json` with offline cache (`%APPDATA%\Rainstaller\catalog-cache.json`), manual refresh, and clean separation of games and mods.
- **General PC Game Mod Support:**
  - Single-file mod installation (e.g., `.dll` into `BepInEx/plugins/`).
  - Archive extraction (`.zip` into game root or subfolder with optional prefix filtering, e.g., `BepInExPack` + plugin packs).
  - Automatic prerequisite resolution (installing a mod automatically downloads and installs its required frameworks/libraries in order).
- **Managed Toggle Lifecycle:**
  - **Install** with live speed/ETA progress and cancellation.
  - **Enable / Disable** instantly from the local mod vault without re-downloading.
  - **Automatic Backup & Restore** of any original game files overwritten by a mod.
  - **User Config Preservation** so both runtime-generated and user-edited archive-shipped config files (e.g., `BepInEx/config/*.cfg`) survive disable and update, with an opt-in checkbox on uninstall.
  - **Single & Batch Update** (`Update` per mod and `Update All` per game) with atomic swap so failed downloads never break an active mod.
  - **Clean Uninstall** removing deployed files, restoring backups, and freeing vault storage.
  - **Drift Detection & Repair** when mod files are externally deleted or verified away by Steam.
- **Smart Game Folder Management:**
  - Automatic Steam library detection across all drives (`SteamPath` + `libraryfolders.vdf` + `appmanifest_<appId>.acf`).
  - Game executable verification before installing.
  - Manual folder picker override, open-in-Explorer shortcut, and reset-to-detected.
- **Settings & Self-Updater:**
  - Appearance switcher (`System` / `Light` / `Dark`, defaulting to Snowberry White Light).
  - Per-game folder management and vault/backup storage overview.
  - Standard GitHub Releases update checker and SHA-256 verified Windows self-updater targeting `https://github.com/renreirin/Rainstaller`.

### Explicitly Deferred (Future Phases)
- **Catalog Source Switcher (Settings):** Adding/switching between multiple custom catalog URLs in Settings (backend config is pre-wired for this).
- **Patches Module:** Introducing launcher/game patch utilities (e.g., PrismLauncher account setup, Steam patch) into a dedicated sidebar section once core mod management is rock-solid.
- **Minecraft / PrismLauncher Modpacks:** Adding a `"minecraft-prism"` install strategy to the modular engine.

### Out of Scope
- Public mod API scraping/browsing (Thunderstore, Nexus Mods, Modrinth).
- Local drag-and-drop mod importing.
- Named modpack profiles or 1-click "Sync Group Set" bundles (individual selection + auto-dependencies only).

---

## 4. Primary User Journeys

### Journey 1 — First-Time Mod Install (GTFO / R.E.P.O. / Lethal Company)
1. User launches Rainstaller; the app loads the remote catalog (or cached copy offline) and auto-detects installed Steam games across all drives.
2. User selects **GTFO** in the left sidebar; the header shows the verified game folder path.
3. User clicks **Install** on *BetterHUD* (which requires *BepInExPack*).
4. Rainstaller automatically queues *BepInExPack* first, then *BetterHUD*, showing calm inline progress and verifying SHA-256 checksums.
5. Both mods stage into the vault, deploy into GTFO's folder, and switch to **ON**.

### Journey 2 — Playing Vanilla Tonight (Instant Toggle)
1. User clicks the **ON/OFF** switch on *BepInExPack* (or individual plugins).
2. Because active plugins depend on *BepInExPack*, Rainstaller prompts: *"Disable BepInExPack and 3 dependent mods?"*
3. User confirms. Deployed mod files are removed cleanly, any backed-up original game files are restored, and user configs remain intact.
4. Tomorrow, toggling them back **ON** restores everything in under a second from the local vault — no download needed.

### Journey 3 — Updating Before Game Night
1. User opens Rainstaller; the sidebar shows a subtle update count on **Lethal Company**.
2. User clicks **Update All (2)** in the header.
3. New versions download and stage safely before replacing old files; enabled/disabled states and user configs are preserved.

### Journey 4 — Inspecting & Uninstalling a Mod
1. User clicks any mod row to open the slide-over detail drawer.
2. User reviews description, version, dependencies, and exact deployed files, then clicks **Uninstall** (or **Repair** if Steam "Verify integrity of game files" removed a file).

---

## 5. Success Criteria

- Clean install, disable, re-enable, update, and uninstall of a multi-mod dependency chain (e.g., `BepInExPack` + 3 plugins) leaves **zero** orphaned mod files and restores original backed-up files byte-for-byte.
- Steam auto-detection finds games installed on secondary drives (`D:\SteamLibrary`, etc.) without manual browsing.
- Cold launch to interactive UI feels instant (< 1s on typical Windows SSD) with a compact single `Rainstaller.exe`.
- Every status state (Enabled, Disabled, Update Available, Conflict, Drifted, Offline Cache) is immediately legible in both Snowberry White Light and Dark modes.
