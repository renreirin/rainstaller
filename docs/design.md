# Rainstaller — System & Architecture Design

> **Status:** Draft for Review  
> **Version:** `v0.1.0`  
> **Repository:** `https://github.com/renreirin/Rainstaller`  
> **Related Docs:** [PRODUCT.md](../PRODUCT.md) · [DESIGN.md](../DESIGN.md)

---

## 1. Intent & Why

**Rainstaller** (`v0.1.0`) is a clean-break, lightweight Windows desktop mod installer for curated PC game mods. Built from the ground up with Wails v2 (Go + Svelte 5), it replaces ad-hoc manual downloads and stateless overwrite scripts with three core guarantees:

1. **Reliable Managed Toggle lifecycle** — Users install, update (single or batch), cleanly uninstall, and instantly enable/disable mods without re-downloading, backed by an immutable local vault and automatic backup/restore of any overwritten game files.
2. **Focused, extensible core** — Ships a rock-solid experience for curated PC game mods first (GTFO, R.E.P.O., Lethal Company, and other BepInEx/DLL/archive games), while structuring both the Go engine and Svelte UI so **Patches**, **Minecraft/PrismLauncher modpacks**, and a **Settings catalog-source switcher** plug in additively later.
3. **Lightweight Modern Minimalist desktop feel** — Fast startup, small single Windows executable (~12–15 MB reusing OS WebView2), native-feeling micro-transitions, and a calm **Snowberry White (`#e6fffc`)** visual identity with optional dark mode.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Lightweight native footprint:** Single Windows executable (`Rainstaller.exe`, ~12–15 MB) built with Wails v2 reusing OS WebView2; low idle RAM; instant launch.
- **Managed Toggle mod engine:** Local immutable mod vault, per-mod deployed file manifest, automatic backup/restore of replaced game files, collision detection, and drift reconciliation/repair.
- **Automatic dependency resolution:** Installing a mod resolves and installs missing prerequisites (e.g., `BepInExPack`) in topological order; disabling/uninstalling a prerequisite warns when active mods depend on it and offers to toggle/remove dependents together.
- **Clean Catalog schema:** Hosted over jsDelivr (`Rainstaller-catalog`); separates `games[]` metadata (Steam AppID detection, executable verification) from explicit `mods[]` install strategies.
- **Multi-drive Steam auto-detection:** Locate games across all configured Steam libraries via registry `SteamPath` + `libraryfolders.vdf` + `appmanifest_<appId>.acf`, with manual folder override.
- **Windows-first self-updater:** Standard GitHub Releases update checking and SHA-256 verified binary swap on Windows.
- **Modern Minimalist UI:** Quiet left sidebar, scannable mod list with instant toggles, slide-over detail drawer, Snowberry White (`#e6fffc`) light-first theme + optional dark mode, and subtle native transitions.

### Non-Goals (Explicitly Deferred to Later Phases)
- **Launcher & game patches** (PrismLauncher offline account patch, Steam patch) — deferred; architecture reserves a clean extension slot in sidebar navigation and Go packages.
- **Minecraft / PrismLauncher modpack extraction** — deferred; `install.type` discriminated union accommodates a future `"minecraft-prism"` strategy without schema breakage.
- **Catalog source switcher UI in Settings** — deferred; backend config and catalog fetcher already read the source URL from config so exposing a multi-source switcher later requires no refactor.
- **Public mod marketplace integration** (Thunderstore, Nexus Mods, Modrinth) and **local drag-and-drop mod import** — out of scope for `v0.1.0`.
- **Named mod presets / 1-click "Sync Group Set" bundles** — explicitly out of scope; users select individual mods with automatic prerequisite resolution.
- **Linux / macOS runtime support** — Windows 10/11 is the primary target; OS-specific Go files keep `_other.go` stubs solely for clean builds and unit tests.

### Anti-Goals (What Would Make This a Failure)
- **Leaving orphaned files or corrupting game installs** on disable, update, or uninstall.
- **Deleting user-edited mod configs** (e.g., `BepInEx/config/*.cfg`) when toggling or updating a mod.
- **Heavy, sluggish UI** (Electron-like footprint, cluttered dashboard chrome, janky unmount transitions, or blocking the UI thread during downloads/extraction).

---

## 3. Constraints & Identity

- **Project Identity:**
  - App name, window title, and UI header: `Rainstaller`
  - Initial version: `0.1.0` (`v0.1.0`)
  - Go module path (`go.mod`): `github.com/renreirin/Rainstaller`
  - Wails config (`wails.json`): `name: "Rainstaller"`, `outputfilename: "Rainstaller"`, `productName: "Rainstaller"`, `productVersion: "0.1.0"`
  - HTTP `User-Agent`: `Rainstaller/0.1.0`
- **Target OS:** Windows 10/11 (x64) with built-in Microsoft Edge WebView2 runtime.
- **Runtime & Toolchain:** Go 1.26+, Wails v2 (`v2.17.x`), Node.js 20+ (build-time only), Vite, Svelte 5, Tailwind CSS v4.
- **Network & Security:**
  - All remote URLs (catalog, mod downloads, GitHub releases) MUST use `https://`.
  - Archive extraction MUST enforce zip-slip path traversal rejection, file count caps, per-entry size caps, and total uncompressed size caps.
  - Self-update downloads MUST verify SHA-256 checksums before executing the Windows swap script.
  - All state/config/cache JSON writes MUST be atomic (write temp file in same directory + flush + rename).
- **Local Storage:** All app data lives under `%APPDATA%\Rainstaller\` (with a configurable vault/backup root override in Settings).
- **Release & Self-Updater Channel:**
  - GitHub repository: `https://github.com/renreirin/Rainstaller`
  - Releases API endpoint: `https://api.github.com/repos/renreirin/Rainstaller/releases/latest`
  - Standard stable GitHub Releases (`v0.1.0`, `v0.2.0`, ...) publishing `Rainstaller.exe` and `Rainstaller.exe.sha256` (drafts and pre-releases skipped automatically).

---

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Verdict |
| :--- | :--- | :--- | :--- |
| **A. Wails v2 + Modular Go + React 19 / Tailwind v4** | Modular Go `internal/` packages + React 19 + Base UI + Tailwind v4. | Familiar ecosystem, but React has no native unmount transitions (requires extra CSS/Base UI wiring or `motion`) and ships a larger JS runtime. | Rejected |
| **B. Wails v2 + Modular Go + Svelte 5 / Tailwind v4 + `bits-ui`** | Modular Go `internal/` packages + Svelte 5 + headless `bits-ui` primitives + Tailwind v4. | **Smallest embedded UI bundle**, **built-in zero-dependency transitions/springs** (`fly`, `fade`, `slide`, `flip`) ideal for Modern Minimalist micro-motion, full Go speed & ~12–15 MB Wails `.exe`. | **Selected** |
| **C. Tauri v2 (Rust) + Lean Frontend** | Rust backend on Tauri v2 + WebView2. | Smallest binary (~4–6 MB), but high Rust rewrite/maintenance cost and slower compiles for a ~6–8 MB difference. | Rejected |

*(Wails v3 was ruled out upfront because it remains pre-stable with breaking API changes.)*

---

## 5. Catalog Schema & Lifecycle

Hosted in a dedicated GitHub repository served over jsDelivr CDN:
- **Default HTTPS URL:** `https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json`
- **Source Override:** Stored in `config.json` (`catalogUrl`, defaulting to the URL above) so a future Settings catalog-source switcher requires no backend refactor.
- **Force Refresh & Caching:** Manual Refresh (`FetchCatalog(true)`) sends `Cache-Control: no-cache` (bypassing stale conditional cache) while normal startup fetches honor `If-None-Match` (`ETag`) when present. On fresh first launch before a live catalog is reachable, the UI renders a calm empty/offline state with a Retry button (no fake bundled mods).

### 5.1 JSON Structure (`schemaVersion: 1`)

```json
{
  "schemaVersion": 1,
  "catalogId": "rainstaller-core",
  "catalogName": "Rainstaller Mods",
  "updatedAt": "2026-12-24T00:00:00Z",
  "games": [
    {
      "id": "gtfo",
      "name": "GTFO",
      "detect": {
        "steamAppId": 493520,
        "steamFolderName": "GTFO",
        "executable": "GTFO.exe"
      }
    },
    {
      "id": "repo",
      "name": "R.E.P.O.",
      "detect": {
        "steamAppId": 3241660,
        "steamFolderName": "REPO",
        "executable": "REPO.exe"
      }
    },
    {
      "id": "lethal-company",
      "name": "Lethal Company",
      "detect": {
        "steamAppId": 1966720,
        "steamFolderName": "Lethal Company",
        "executable": "Lethal Company.exe"
      }
    }
  ],
  "mods": [
    {
      "id": "gtfo-bepinex",
      "gameId": "gtfo",
      "name": "BepInExPack GTFO",
      "summary": "Core Unity modding framework required by all GTFO plugins",
      "description": "Preconfigured BepInEx IL2CPP build for GTFO.",
      "author": "BepInEx",
      "version": "3.2.2",
      "role": "framework",
      "tags": ["bepinex", "core"],
      "download": {
        "url": "https://cdn.example.com/gtfo/BepInExPack-3.2.2.zip",
        "filename": "BepInExPack-3.2.2.zip",
        "size": 14820411,
        "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
      },
      "install": {
        "type": "archive",
        "targetDir": ".",
        "stripPrefix": "BepInExPack_GTFO",
        "preservePaths": ["BepInEx/config/**", "doorstop_config.ini"]
      }
    },
    {
      "id": "gtfo-better-hud",
      "gameId": "gtfo",
      "name": "BetterHUD",
      "summary": "Cleaner stamina, ammo, and teammate status indicators",
      "description": "Lightweight HUD refinement plugin.",
      "author": "Community",
      "version": "1.2.0",
      "role": "plugin",
      "requires": ["gtfo-bepinex"],
      "download": {
        "url": "https://cdn.example.com/gtfo/BetterHUD-1.2.0.dll",
        "filename": "BetterHUD.dll",
        "size": 148480,
        "sha256": "..."
      },
      "install": {
        "type": "file",
        "targetDir": "BepInEx/plugins/BetterHUD"
      }
    }
  ]
}
```

### 5.2 Validation & Forward-Compatibility Rules
- **Schema gate:** `schemaVersion` MUST equal `1`. Higher versions return a clear "Please update Rainstaller to read this catalog" message.
- **Game references:** Every `mod.gameId` MUST match a defined `game.id`.
- **Dependency DAG:** Every ID in `mod.requires` MUST exist within the same `gameId`, and the dependency graph MUST be acyclic (verified via DFS on catalog load; invalid catalogs are rejected before overwriting cache).
- **Install strategy union:**
  - `"file"`: Places downloaded file into `targetDir` (optional `targetName` overrides `download.filename`).
  - `"archive"`: Extracts `.zip` archive into `targetDir`, optionally filtering via `stripPrefix`, applying optional `exclude` glob patterns, and marking user-editable config globs via optional `preservePaths`.
    - **`stripPrefix` semantics *(design call)*:** **Filter mode** — when `stripPrefix` is non-empty, extract *only* entries under `stripPrefix/` (stripping the prefix) and silently ignore sibling root metadata (`manifest.json`, `README.md`, `icon.png`, `CHANGELOG.md`) common in Thunderstore/BepInEx archives so they never pollute the game root or cause false conflicts.
    - **Default root metadata exclusion:** Case-insensitive root-level Thunderstore metadata (`manifest.json`, `icon.png`, `readme.md`, `changelog.md`, `license`, `license.md`, `license.txt`) is always ignored during archive extraction (after `stripPrefix`, if set), while nested files with those names are preserved. Custom glob exclusions use optional `install.exclude`.
  - Unknown `install.type` values (e.g., future `"minecraft-prism"`) do **not** fail catalog load; those entries are marked `unsupportedStrategy: true` so the UI displays "Requires a newer version of Rainstaller."
- **Update detection *(design call)*:** Compare `catalog.version != installed.version` using exact string inequality (not strict SemVer `>`), supporting non-SemVer BepInEx versions (`5.4.2100`, date tags) and catalog rollbacks cleanly.
- **Removed / unlisted catalog mods *(design call)*:** The game mod list is rendered as the union of `catalog.mods` and `state.json`. Any installed mod no longer present in the remote catalog remains listed with an `"Unlisted"` badge so users can still toggle, inspect, or cleanly uninstall it and restore backups.
- **Integrity:** `download.url` MUST be HTTPS. `download.sha256` is optional in the schema (recommended for all entries) and strictly verified whenever non-empty.
- **Offline caching:** Successful remote fetches update `%APPDATA%\Rainstaller\catalog-cache.json` atomically and store HTTP `ETag` when present. Network errors fall back transparently to the cached catalog with a quiet offline indicator (`source: "cache"`).

---

## 6. Go Backend Architecture

Thin Wails binding layer (`app.go`) delegating to focused `internal/` packages:

```text
.
├── main.go                       # Wails v2 startup, resizable window, embedded frontend
├── app.go                        # Thin Wails-bound facade & event emitter
├── wails.json                    # Rainstaller Wails v2 config (productVersion 0.1.0)
├── go.mod                        # module github.com/renreirin/Rainstaller
├── internal/
│   ├── config/                   # AppData paths, config.json load/save, theme & folder prefs
│   ├── catalog/                  # Catalog schema types, HTTPS fetch, ETag, DAG validation, cache
│   ├── steam/                    # Registry SteamPath, libraryfolders.vdf + appmanifest parser
│   ├── download/                 # Streaming HTTPS downloader, SHA-256 check, cancel registry
│   ├── vault/                    # Immutable mod staging dir, safe zip/file extractor
│   ├── state/                    # state.json manifest store, atomic persistence, backup index
│   ├── deploy/                   # Managed Toggle engine (install, enable, disable, update, uninstall, reconcile)
│   ├── updater/                  # GitHub Releases check + SHA-256 verified Windows exe swap
│   └── platform/                 # OS helpers: open folder, hidden exec, exe swap (_windows.go / _other.go)
└── frontend/                     # Svelte 5 + TypeScript + Tailwind v4 + bits-ui
```

### 6.1 Managed Toggle Engine (`internal/vault`, `internal/deploy`, `internal/state`)

#### On-Disk Storage Layout
```text
%APPDATA%\Rainstaller\
├── config.json                              # User settings (theme, game folders, catalog URL, vault root)
├── catalog-cache.json                       # Last validated Catalog JSON + ETag metadata
├── state.json                               # Installed mods, enabled flags, deployedRoot per game, file manifests, backup index
├── vault\
│   └── <gameId>\
│       └── <modId>\
│           └── <version>\                   # Immutable extracted payload (ready for offline enable/repair)
└── backups\
    └── <gameId>\
        └── <sha256-of-relpath>.bak          # Original pre-mod game files (mapped in state.json)
```

*(If the user configures a custom vault/backup root in Settings, `vault\` and `backups\` live under that root while `config.json` and `state.json` remain in `%APPDATA%\Rainstaller\`.)*

#### Why Copy-Deploy (Instead of Hardlinks/Symlinks)
Deployed files are **copied** from the immutable `vault/` directory into the game folder rather than hardlinked or symlinked:
1. Works seamlessly when `%APPDATA%` (usually `C:`) and Steam libraries (often `D:` / `E:`) are on different drives.
2. Requires zero Windows Administrator / Developer Mode privileges (unlike symlinks).
3. Guarantees vault immutability even if a game or user edits a deployed file in place.

#### Core Operations (Serialized per `gameId` with `sync.Mutex`)
1. **Install (`InstallMod(gameId, modId)`)**
   - Validate game folder exists and `game.detect.executable` is present.
   - Compute topological install plan: `[missing/disabled deps..., targetMod]`.
   - Download each missing mod to a temporary file (emitting `download:progress` throttled ~10 Hz), verify `sha256` if set, and stage into `vault/<gameId>/<modId>/<version>/`.
   - Before mutating the game folder, run **collision check**: if any relative path in the staged payload is already owned by a *different enabled* mod, abort with a structured `ConflictError` naming the conflicting mod and path.
   - For each relative file in the staged payload:
     - If an unowned file already exists at the destination path, copy it to `backups/<gameId>/` and register the backup entry in `state.json`. *(If installing a `"framework"` mod into a folder that already has an unmanaged `BepInEx/` directory from a prior manual install, surface a one-time notice/warning dialog so the user knows pre-existing unmanaged files are being backed up rather than silently merged.)*
     - Copy staged file to destination (creating parent directories as needed).
   - Commit the mod's deployed file manifest (`relPath`, `sha256`, `size`, `backedUp`, `preserve`) and `enabled: true` atomically to `state.json`.
2. **Config Preservation Rule *(design call)*:**
   - Any untracked file created after install (e.g., runtime-generated `BepInEx/config/*.cfg`, logs) is **never** touched by Disable, Update, or Uninstall.
   - Any tracked file matching `install.preservePaths` or the built-in default glob `BepInEx/config/**` is hash-checked against its originally deployed `sha256` in `state.json`: if the user has modified it on disk, Disable and Update **leave the user's modified file intact**. Uninstall preserves modified config files by default, with an opt-in checkbox (`removeModifiedConfigs`) in the Uninstall confirmation dialog.
3. **Disable (`DisableMod(gameId, modId, cascade)`)**
   - Find enabled mods that depend on `modId`. If any exist and `!cascade`, return a structured `DependentsError` listing them so the UI prompts for confirmation.
   - Process target (and cascaded dependents in reverse topological order):
     - Remove each file listed in the mod's deployed manifest (skipping modified preserved config files per Rule 2 above).
     - Prune empty directories that became empty along removed file paths (never deleting the game root).
     - Restore any backed-up original file from `backups/<gameId>/` if no other enabled mod claims that path, then delete the backup blob once restored.
   - Set `enabled: false` in `state.json`. Keep `vault/` intact for instant offline re-enable.
4. **Enable (`EnableMod(gameId, modId, enableDeps)`)**
   - Check required dependencies; if any are disabled and `!enableDeps`, return `MissingDepsError` so the UI offers one-click enable-with-dependencies.
   - Run collision check against currently enabled mods.
   - Re-deploy files directly from `vault/<gameId>/<modId>/<version>/` (skipping overwrite of preserved user-modified config files if already present, backing up any newly present unowned non-config files) and mark `enabled: true`.
5. **Update (`UpdateMod(gameId, modId)` / `UpdateAll(gameId)`)**
   - Download and stage the new version into `vault/<gameId>/<modId>/<newVersion>/` *before* touching the current install (so a failed/cancelled download leaves the working mod completely intact).
   - If currently enabled: undeploy old manifest (applying Config Preservation Rule 2 and restoring backups only for paths not in the new version), run collision check, deploy new version, update `state.json`.
   - If currently disabled: swap vault pointer & version in `state.json` without deploying.
   - Remove the superseded old vault directory after `state.json` commits.
6. **Uninstall (`UninstallMod(gameId, modId, cascade, removeModifiedConfigs)`)**
   - If enabled, execute `DisableMod` logic first (respecting dependent checks and `removeModifiedConfigs`).
   - Delete `vault/<gameId>/<modId>/` and remove the mod entry from `state.json`.
7. **Reconcile & Repair (`ReconcileGame(gameId)`, `VerifyModIntegrity(gameId, modId)`, `RepairMod(gameId, modId)`) *(design call)*:**
   - **Fast Reconcile (synchronous on game selection/refresh, <1 ms):** Checks `os.Stat` (existence + file size) of every non-preserved deployed file and confirms the vault directory exists. Missing or mismatched non-preserved files mark the mod `status: "drifted"` (preserved user-edited config files never falsely trigger drift).
   - **Deep Verify / Repair (on-demand in Mod Drawer):** Computes full SHA-256 hashes against the manifest and re-deploys missing/corrupted files from the vault (or re-downloads if the vault was manually deleted).
8. **Changing Game Folder or Vault Root After Install *(design call)*:**
   - **Game folder change (`SetGameFolder` / `ResetGameFolder`):** `state.json` stores `deployedRoot` per game. If any mods are currently enabled in the previous folder, return `ERR_ENABLED_MODS_EXIST` so the UI offers **"Disable mods & switch folder"** (atomically disabling/restoring backups in the old folder before updating the folder path).
   - **Vault/backup root change (`SetVaultRoot`):** Blocked if any download/mod operation is in flight; when idle, performs an atomic copy → verify file count/size → update `config.json` → delete old vault/backup directories (emitting `storage:migrate` progress events).

### 6.2 Steam Multi-Library Auto-Detection (`internal/steam`)
1. Locate Steam root via Windows registry `HKCU\Software\Valve\Steam\SteamPath` (fallback: `C:\Program Files (x86)\Steam`).
2. Parse `<SteamPath>\steamapps\libraryfolders.vdf` (lightweight custom Valve KeyValues parser — zero external dependencies) to enumerate all Steam library roots across every drive.
3. For each game with `detect.steamAppId`: look for `<library>\steamapps\appmanifest_<appId>.acf`, read `"installdir"`, and resolve `<library>\steamapps\common\<installdir>`.
4. Fallback: check `<library>\steamapps\common\<detect.steamFolderName>` across all libraries.
5. Verify `<resolvedDir>\<detect.executable>` exists before marking the folder **Verified**.

### 6.3 Wails Binding Surface (`app.go`)

| Category | Go Methods Exposed to Frontend | Events Emitted |
| :--- | :--- | :--- |
| **Catalog** | `FetchCatalog(force bool)`, `GetCatalogMeta()` | `catalog:source` (`remote` \| `cache`) |
| **Games** | `DetectGameFolder(gameId)`, `SetGameFolder(gameId, path)`, `ResetGameFolder(gameId)`, `ChooseFolder(title)`, `OpenFolder(path)`, `VerifyGameFolder(gameId)` | — |
| **Mods** | `GetGameState(gameId)`, `InstallMod(gameId, modId)`, `CancelOperation(modId)`, `EnableMod(gameId, modId, cascade)`, `DisableMod(gameId, modId, cascade)`, `UpdateMod(gameId, modId)`, `UninstallMod(gameId, modId, cascade, removeModifiedConfigs)`, `VerifyModIntegrity(gameId, modId)`, `RepairMod(gameId, modId)` | `download:progress`, `mod:op` (`stage`, `percent`, `message`), `state:changed` |
| **Settings** | `GetSettings()`, `UpdateSettings(patch)`, `SetVaultRoot(path)`, `GetStorageStats()`, `ClearOrphanCache()` | `storage:migrate` |
| **Updater** | `GetAppVersion()`, `CheckForUpdate()`, `ApplyAppUpdate(exeUrl, sha256Url)` | `appupdate:progress` |

*(Structured errors are returned with machine-readable error codes — e.g. `ERR_CONFLICT`, `ERR_DEPENDENTS`, `ERR_MISSING_DEPS`, `ERR_ENABLED_MODS_EXIST`, `ERR_GAME_EXE_MISSING`, `ERR_SHA256_MISMATCH`, `ERR_CANCELLED` — so the Svelte UI renders crisp, actionable dialogs rather than raw error strings.)*

---

## 7. Frontend Architecture (Svelte 5)

### 7.1 Stack
- **Framework:** Svelte 5 (Runes: `$state`, `$derived`, `$effect`) + TypeScript + Vite
- **Styling:** Tailwind CSS v4 with semantic CSS custom properties defined in [DESIGN.md](../DESIGN.md)
- **UI Primitives:** `bits-ui` (headless accessible Svelte 5 primitives: `Switch`, `Dialog`, `DropdownMenu`, `Tooltip`) wrapped in local Modern Minimalist components (`frontend/src/lib/components/ui/`)
- **Icons:** `@lucide/svelte` (`strokeWidth={1.75}`)
- **Typography:** `@fontsource-variable/geist` + `@fontsource-variable/geist-mono` (bundled offline inside `Rainstaller.exe`)
- **Testing:** Vitest + `@testing-library/svelte`

### 7.2 Module Layout
```text
frontend/src/
├── app.css                         # Tailwind v4 + Snowberry White Light/Dark tokens
├── App.svelte                      # Shell layout, keyboard shortcuts, global dialogs
└── lib/
    ├── api/
    │   └── bridge.ts               # Typed wrapper around Wails Go bindings + event listeners
    ├── types/
    │   └── models.ts               # Catalog, GameState, ModRecord, OperationProgress, Errors
    ├── stores/
    │   ├── catalog.svelte.ts       # Catalog state, source status, refresh
    │   ├── workspace.svelte.ts     # Selected game/view, search, filter, drawer modId
    │   ├── mods.svelte.ts          # Per-game installed/enabled state, optimistic locks, ops
    │   ├── settings.svelte.ts      # Theme (system/light/dark), folders, storage stats
    │   └── updater.svelte.ts       # App version + GitHub update state
    └── components/
        ├── ui/                     # Switch, Dialog, Button, Badge, Tooltip, Input (bits-ui)
        ├── Sidebar.svelte          # Brand, Games list, future Tools slot, download pill, Settings
        ├── GameHeader.svelte       # Game title, verified folder chip, Refresh, Update All
        ├── ModToolbar.svelte       # Segmented filter (All / Installed / Updates) + Search
        ├── ModRow.svelte           # Scannable row, toggle, install/update action, inline progress
        ├── ModDrawer.svelte        # Slide-over detail panel (description, deps, files, repair/uninstall)
        ├── SettingsView.svelte     # Appearance, Game Folders, Storage, Catalog Source, About
        └── ActionDialog.svelte     # Dependent warning / Conflict details / Uninstall confirmation
```

### 7.3 Key Frontend Behaviors
- **Keyboard shortcuts:** `Ctrl+1..9` jump to games, `Ctrl+,` opens Settings, `Ctrl+R` refreshes catalog, `/` focuses search, `Esc` closes active dialog or slide-over drawer.
- **No layout shift on active ops:** Downloading/extracting shows a slim inline progress bar inside the mod row and a compact summary pill in the sidebar footer, allowing users to switch games while downloads continue safely in Go.
- **Error resilience:** Catalog fetch failures preserve cached data with a non-blocking subtle banner; per-mod errors surface inline or in `ActionDialog` with actionable recovery (e.g., "Locate Game Folder", "Disable Dependents Too").

---

## 8. Testing & Verification Strategy

- **Go unit & integration tests (`go test ./...`):**
  - `internal/catalog`: schema validation, cyclic dependency rejection, unknown `install.type` tolerance, ETag/cache fallback, HTTPS enforcement.
  - `internal/steam`: `libraryfolders.vdf` and `appmanifest_*.acf` parsing across multi-drive fixtures.
  - `internal/vault`: zip-slip rejection (`../`), zip-bomb byte/entry cap enforcement, `stripPrefix` filter normalization.
  - `internal/deploy`: full Managed Toggle lifecycle on `t.TempDir()` — install with deps, collision detection, backup & restore of original game files, disable preserving both untracked and user-edited `BepInEx/config/*.cfg`, enable from vault offline, update preserving enabled/disabled state & cleaning old vault version, uninstall cascade, drift reconcile & repair, folder switch guard.
  - `internal/updater`: semver comparison against `renreirin/Rainstaller` releases, SHA-256 verification, swap script generation.
- **Frontend tests (`npm test`):**
  - Store logic (`mods.svelte.ts`, `catalog.svelte.ts`, `settings.svelte.ts`) against mocked `bridge.ts`.
  - Component tests for `ModRow`, `ModDrawer`, and `ActionDialog` (toggle confirmation flows, filter counts, keyboard `Esc` dismissal).
- **End-to-end build check:** `wails build` producing a clean Windows `Rainstaller.exe` with embedded Svelte 5 assets.

---

## 9. Left to the Builder

The implementation plan and builder may reasonably decide:
- Exact zip-bomb limits (suggested defaults: 5,000 entries, 512 MiB single file, 2 GiB total archive).
- Exact Go error serialization format between `app.go` and `bridge.ts` (e.g., structured JSON error envelope vs typed result struct with `Error *AppError`).
- Exact Svelte 5 store decomposition and whether `ModList` virtualizes rows (unnecessary under ~200 mods per game).
- Initial sample catalog JSON file (e.g., `docs/catalog.example.json`) to help bootstrap `renreirin/Rainstaller-catalog`.
- Exact `config.json` / `state.json` internal schema version fields for future migrations.
