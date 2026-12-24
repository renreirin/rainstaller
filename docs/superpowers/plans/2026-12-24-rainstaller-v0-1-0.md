# Rainstaller v0.1.0 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Rainstaller `v0.1.0`, a lightweight Windows desktop mod installer (Wails v2 + Go + Svelte 5) with a Managed Toggle vault engine, multi-drive Steam auto-detection, HTTPS catalog caching, Windows self-updater, and Snowberry White Modern Minimalist UI.

**Architecture:** Thin Wails v2 binding facade (`app.go`) delegating to isolated Go packages (`internal/config`, `internal/errs`, `internal/catalog`, `internal/steam`, `internal/download`, `internal/vault`, `internal/state`, `internal/deploy`, `internal/updater`, `internal/platform`) with per-game mutex serialization and copy-deploy from an immutable local vault. Frontend uses Svelte 5 Runes stores over a typed Wails bridge, `bits-ui` headless primitives, Tailwind CSS v4 tokens, offline Geist fonts, and native Svelte transitions.

**Tech Stack:** Go 1.26+ (installed: 1.27.5), Wails v2 (`v2.17.x`, installed: v2.17.4), Node.js 20+, Vite, Svelte 5, TypeScript, Tailwind CSS v4, `bits-ui`, `@lucide/svelte`, `@fontsource-variable/geist`, `@fontsource-variable/geist-mono`, Vitest, `@testing-library/svelte`.

**Spec:** [docs/design.md](../../design.md) · [PRODUCT.md](../../../PRODUCT.md) · [DESIGN.md](../../../DESIGN.md)

## Global Constraints

- **Identity:** App name, window title, and header `Rainstaller`; version `0.1.0` (`v0.1.0`); Go module `github.com/renreirin/Rainstaller`; `wails.json` `name: "Rainstaller"`, `outputfilename: "Rainstaller"`, `productName: "Rainstaller"`, `productVersion: "0.1.0"`; HTTP `User-Agent: Rainstaller/0.1.0`.
- **Target & Toolchain:** Windows 10/11 (x64) primary target with `_other.go` stubs for non-Windows builds/tests; Go `1.26+`, Wails `v2.17.x`, Node `20+`.
- **Network & Security:** All remote URLs (catalog, mod downloads, GitHub releases, redirects) MUST use `https://`; archive extraction MUST reject zip-slip traversal, symlinks, and enforce entry count / per-file / total uncompressed byte caps; self-update MUST verify SHA-256 before running swap script; all JSON persistence (`config.json`, `catalog-cache.json`, `state.json`) MUST be atomic (temp file in same dir + sync + rename).
- **Storage & Deployment:** App data lives in `%APPDATA%\Rainstaller\` (`config.json`, `catalog-cache.json`, `state.json`, `vault\`, `backups\`) with configurable `vault\`/`backups\` root override; copy-deploy only (no hardlinks/symlinks); never delete untracked files or user-modified preserved configs (`install.preservePaths` + built-in `BepInEx/config/**`) on Disable/Update, and only delete modified configs on Uninstall when `removeModifiedConfigs=true`.
- **Catalog & Updater Endpoints:** Default catalog `https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json`; GitHub Releases API `https://api.github.com/repos/renreirin/Rainstaller/releases/latest` expecting `Rainstaller.exe` and `Rainstaller.exe.sha256` (skipping drafts/prereleases); update detection uses exact string inequality `catalog.version != installed.version`.
- **UI & Design System:** Snowberry White light-first default (`#e6fffc` `--brand-soft`, `#0f766e` `--brand`, `#ffffff` canvas) + Dark counterpart (`#0d1618` canvas, `#5eead4` `--brand`, `rgba(230,255,252,0.11)` `--brand-soft`); `1080×720` default / `880×600` min window, `220px` sidebar, `64px` header, `380px` drawer, `#ffffff` initial Wails background; offline Geist + Geist Mono with `tabular-nums` on dynamic numbers; `@lucide/svelte` `strokeWidth={1.75}`; Svelte native transitions respecting `prefers-reduced-motion`; shortcuts `Ctrl+1..9`, `Ctrl+,`, `Ctrl+R`, `/`, `Esc`.

## Review Focus

1. **Windows case-insensitive paths & mixed `/` vs `\` separators** — Collision detection, backup indexing, and `preservePaths` matching must normalize slashes and compare paths case-insensitively so `BepInEx/Config/Mod.cfg` and `bepinex\config\mod.cfg` never miss a collision or clobber user configs (pinned in Tasks 4 & 5).
2. **Failed mid-deploy / locked Windows file I/O** — If copying or removing fails mid-operation (e.g., game process holds a `.dll` open), `InstallMod` rolls back files it already wrote and `UpdateMod` leaves `state.json` and existing files intact without losing backups (pinned in Tasks 5 & 6).
3. **Corrupt or truncated JSON files on disk** — Corrupt `catalog-cache.json` must be ignored gracefully so remote fetch recovers; corrupt `config.json` must return a clear error rather than silently wiping saved game folders (pinned in Tasks 1 & 2).
4. **Zip archive attacks (backslash traversal `..\`, symlinks, spoofed header sizes)** — Extraction must normalize `\` before checking traversal, reject symlink mode entries, and enforce per-file and total byte caps on *actual* decompressed bytes via `io.LimitReader`, not just zip headers (pinned in Task 4).
5. **Transitive (3+ level) and diamond dependency graphs** — Diamond install (`A→B,C; B,C→D`) must install `D` once; disabling or uninstalling a base framework must find *all* transitive dependents and undeploy in reverse topological order (pinned in Tasks 5 & 6).

---

## File Structure

```text
.
├── go.mod / go.sum                      # Go module github.com/renreirin/Rainstaller
├── wails.json                           # Wails v2 build & product metadata
├── main.go                              # Wails window config + embedded frontend/dist
├── app.go / app_test.go                 # Thin Wails-bound facade & event emitter
├── docs/catalog.example.json            # Validated sample catalog for Rainstaller-catalog
├── internal/
│   ├── config/                          # Atomic file writer, AppData paths, config.json
│   ├── errs/                            # Structured AppError codes & JSON wire serialization
│   ├── catalog/                         # Schema v1 types, validation, DAG check, HTTPS/ETag cache
│   ├── steam/                           # Zero-dep VDF/ACF parser, multi-drive library detector
│   ├── download/                        # Streaming HTTPS downloader, SHA-256, cancel registry
│   ├── vault/                           # Safe zip/file extractor, glob matcher, immutable vault
│   ├── state/                           # state.json schema, atomic store, backup key helpers
│   ├── deploy/                          # Managed Toggle engine (core, lifecycle, reconcile, storage)
│   ├── updater/                         # GitHub Releases check, SHA-256 verify, Windows swap script
│   └── platform/                        # OS hooks: OpenFolder, Steam registry, detached swap exec
└── frontend/
    ├── package.json / vite.config.ts / vitest.config.ts / tsconfig.json / index.html
    └── src/
        ├── app.css / main.ts / App.svelte
        └── lib/
            ├── types/models.ts          # TS types matching Go wire structs + MergedModItem
            ├── api/bridge.ts            # Wails runtime wrapper + AppError parser
            ├── stores/                  # catalog, workspace, mods, settings, updater (.svelte.ts)
            └── components/
                ├── ui/                  # Switch, Dialog, Button, Badge, Tooltip, Input (bits-ui)
                ├── Sidebar.svelte
                ├── GameHeader.svelte
                ├── ModToolbar.svelte
                ├── ModRow.svelte
                ├── ModDrawer.svelte
                ├── ActionDialog.svelte
                └── SettingsView.svelte
```

---

### Task 1: Project Scaffold, Atomic Config Store & Platform Helpers

**Files:**
- Create: `.gitignore`
- Create: `go.mod`
- Create: `wails.json`
- Create: `internal/config/atomic.go`
- Create: `internal/config/config.go`
- Create: `internal/config/config_test.go`
- Create: `internal/platform/platform.go`
- Create: `internal/platform/platform_windows.go`
- Create: `internal/platform/platform_other.go`
- Create: `internal/platform/platform_test.go`

**Interfaces:**
- Consumes: Go standard library (`os`, `path/filepath`, `encoding/json`), `golang.org/x/sys/windows/registry` (Windows build tag only).
- Produces:
  - `config.AppVersion = "0.1.0"`, `config.UserAgent = "Rainstaller/0.1.0"`, `config.DefaultCatalogURL`
  - `config.WriteFileAtomic(path string, data []byte, perm os.FileMode) error`
  - `config.Config{SchemaVersion int, Theme string, CatalogURL string, VaultRoot string, GameFolders map[string]string}`
  - `config.ConfigPatch{Theme *string, CatalogURL *string, VaultRoot *string, GameFolders map[string]string}`
  - `config.Store` with `NewStore(baseDir string) *Store`, `DefaultStore() (*Store, error)`, `Load() (Config, error)`, `Save(cfg Config) error`, `Update(patch ConfigPatch) (Config, error)`, `ConfigPath() string`, `CatalogCachePath() string`, `StatePath() string`, `VaultDir(cfg Config) string`, `BackupsDir(cfg Config) string`
  - `platform.OpenFolder(path string) error`, `platform.ReadSteamRegistryPath() (string, error)`, `platform.LaunchSwapScript(scriptPath string) error`

- [ ] **Step 1: Initialize `.gitignore`, Go module, and `wails.json`**

Create `.gitignore` (ignoring `build/bin/`, `frontend/node_modules/`, `frontend/dist/*` with `!frontend/dist/.gitkeep`, `.superpowers/`, `*.exe`, `.DS_Store`), `go.mod` (`module github.com/renreirin/Rainstaller`, `go 1.26`), and `wails.json` with `name: "Rainstaller"`, `outputfilename: "Rainstaller"`, `frontend:install: "pnpm install"`, `frontend:build: "pnpm run build"`, `frontend:dev:watcher: "pnpm run dev"`, `frontend:dev:serverUrl: "auto"`, `info: { productName: "Rainstaller", productVersion: "0.1.0" }`. Run `go get github.com/wailsapp/wails/v2@v2.17.4 golang.org/x/sys/windows/registry`.

- [ ] **Step 2: Write failing tests for `internal/config` and `internal/platform`**

In `internal/config/config_test.go`:
```go
func TestConfigDefaultsWhenMissing(t *testing.T) {
	store := NewStore(t.TempDir())
	cfg, err := store.Load()
	// assert err == nil, cfg.SchemaVersion == 1, cfg.Theme == "light",
	// cfg.CatalogURL == DefaultCatalogURL, cfg.VaultRoot == "", cfg.GameFolders != nil
}

func TestConfigSaveLoadAndUpdateAtomic(t *testing.T) {
	store := NewStore(t.TempDir())
	theme := "dark"
	updated, err := store.Update(ConfigPatch{Theme: &theme, GameFolders: map[string]string{"gtfo": `D:\Games\GTFO`}})
	// assert persisted reload matches, VaultDir defaults to <base>/vault, custom VaultRoot redirects VaultDir & BackupsDir while ConfigPath/StatePath stay in baseDir
	// assert no leftover *.tmp files in baseDir after WriteFileAtomic
}

func TestConfigCorruptJSONReturnsErrorWithoutOverwriting(t *testing.T) {
	dir := t.TempDir()
	store := NewStore(dir)
	os.WriteFile(store.ConfigPath(), []byte("{broken"), 0o644)
	_, err := store.Load()
	// assert err != nil and file content is still "{broken"
}

func TestConfigRejectsInvalidTheme(t *testing.T) {
	store := NewStore(t.TempDir())
	bad := "neon"
	_, err := store.Update(ConfigPatch{Theme: &bad})
	// assert err != nil
}
```

In `internal/platform/platform_test.go`:
```go
func TestOpenFolderRejectsEmptyPath(t *testing.T) {
	if err := OpenFolder(""); err == nil {
		t.Fatal("expected error for empty path")
	}
}
```

- [ ] **Step 3: Run tests to verify failure**

Run: `go test ./internal/config/... ./internal/platform/...`
Expected: FAIL (packages/symbols undefined).

- [ ] **Step 4: Implement `internal/config` and `internal/platform`**

- `internal/config/atomic.go`: `WriteFileAtomic` creates temp file in `filepath.Dir(path)` via `os.CreateTemp`, writes bytes, calls `Sync()` and `Close()`, removes temp on error, and atomically replaces `path` via `os.Rename`.
- `internal/config/config.go`: Implements `Config`, `ConfigPatch`, `Store` (default `Theme: "light"`, valid themes `"system"|"light"|"dark"`, default `CatalogURL: DefaultCatalogURL`). `DefaultStore()` uses `os.UserConfigDir()` + `"Rainstaller"`.
- `internal/platform/platform.go`: Common validation (`OpenFolder` checks non-empty existing dir before delegating to `openFolderOS`).
- `internal/platform/platform_windows.go` (`//go:build windows`): `openFolderOS` launches `explorer.exe <path>`; `ReadSteamRegistryPath` reads `HKCU\Software\Valve\Steam\SteamPath`; `LaunchSwapScript` runs `cmd.exe /C <scriptPath>` with `SysProcAttr{HideWindow: true, CreationFlags: windows.DETACHED_PROCESS | windows.CREATE_NO_WINDOW}` and `Start()` without waiting.
- `internal/platform/platform_other.go` (`//go:build !windows`): clean stubs returning `errors.New("unsupported platform")` so `go test ./...` builds everywhere.

- [ ] **Step 5: Run tests to verify pass**

Run: `go test -v ./internal/config/... ./internal/platform/...`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add .gitignore go.mod go.sum wails.json internal/config internal/platform
git commit -m "feat: scaffold project, atomic config store, and platform helpers"
```

---

### Task 2: Structured Error Model & Catalog Engine

**Files:**
- Create: `internal/errs/errors.go`
- Create: `internal/errs/errors_test.go`
- Create: `internal/catalog/types.go`
- Create: `internal/catalog/validate.go`
- Create: `internal/catalog/client.go`
- Create: `internal/catalog/catalog_test.go`
- Create: `docs/catalog.example.json`

**Interfaces:**
- Consumes: `config.WriteFileAtomic`, `config.UserAgent`, `config.DefaultCatalogURL`.
- Produces:
  - `errs.AppError{Code string, Message string, Details map[string]any}` implementing `error` (formats as `RAINSTALLER_ERR:<json>`)
  - Error codes: `CodeConflict`, `CodeDependents`, `CodeMissingDeps`, `CodeEnabledModsExist`, `CodeGameExeMissing`, `CodeSHA256Mismatch`, `CodeCancelled`, `CodeSchemaUnsupported`, `CodeValidation`, `CodeBusy`, `CodeNotFound`
  - `errs.New(code, message string, details ...map[string]any) *AppError`, `errs.As(err error) (*AppError, bool)`
  - `catalog.Catalog`, `catalog.Game`, `catalog.GameDetect`, `catalog.Mod`, `catalog.ModDownload`, `catalog.ModInstall`, `catalog.FetchResult`, `catalog.CatalogMeta`
  - `catalog.Validate(c *Catalog) error`
  - `catalog.Client` (`NewClient(httpClient *http.Client, cachePath string, userAgent string) *Client`): `Fetch(ctx context.Context, rawURL string, force bool) (FetchResult, error)`, `Meta() (CatalogMeta, error)`, `LoadCache() (*Catalog, string, error)`

- [ ] **Step 1: Write failing tests for `internal/errs` and `internal/catalog`**

In `internal/errs/errors_test.go`: assert `AppError.Error()` starts with `"RAINSTALLER_ERR:"`, round-trips JSON `{code, message, details}`, and `errs.As` unwraps wrapped errors.

In `internal/catalog/catalog_test.go`:
```go
func TestValidateValidExampleCatalog(t *testing.T) {
	// Read ../../docs/catalog.example.json, unmarshal, assert Validate == nil
}

func TestValidateRejectsHigherSchemaVersion(t *testing.T) {
	// schemaVersion: 2 -> errs.CodeSchemaUnsupported with "Please update Rainstaller to read this catalog"
}

func TestValidateRejectsCyclicAndCrossGameDeps(t *testing.T) {
	// 2-node cycle A->B->A, 3-node cycle A->B->C->A, missing dep ID, cross-game dep ID -> all rejected
}

func TestValidateRejectsNonHTTPSAndBadSHA256(t *testing.T) {
	// http:// download URL -> error; invalid 10-char sha256 -> error; empty sha256 -> allowed
}

func TestValidateMarksUnknownInstallStrategyUnsupported(t *testing.T) {
	// install.type = "minecraft-prism" -> Validate returns nil and mod.UnsupportedStrategy == true
}

func TestClientFetchETagCacheAndForceRefresh(t *testing.T) {
	// httptest.NewTLSServer returning ETag "v1" + valid catalog
	// 1) Fetch(false) -> Source == "remote", writes catalog-cache.json, sends User-Agent Rainstaller/0.1.0
	// 2) Fetch(false) -> sends If-None-Match: "v1", server returns 304 -> Source == "remote", returns cached catalog
	// 3) Fetch(true) -> sends Cache-Control: no-cache and NO If-None-Match
	// 4) Close server -> Fetch(false) falls back to cache with Source == "cache" and non-empty OfflineError
}

func TestClientFetchNoCacheOfflineReturnsNone(t *testing.T) {
	// Fresh temp dir, unreachable TLS URL -> FetchResult{Catalog: nil, Source: "none"} + OfflineError
}

func TestClientFetchCorruptCacheRecoversFromRemote(t *testing.T) {
	// Write "{corrupt" to catalog-cache.json -> Fetch(false) ignores corrupt cache, fetches remote, overwrites cache cleanly
}

func TestClientFetchRejectsHTTPURL(t *testing.T) {
	// http://example.com/catalog.json -> error without network request
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/errs/... ./internal/catalog/...`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/errs`, `internal/catalog`, and `docs/catalog.example.json`**

- `internal/errs/errors.go`: `AppError` struct, constants, `New`, `Error()` returning `"RAINSTALLER_ERR:" + json`, `As`.
- `internal/catalog/types.go`: JSON structs matching `docs/design.md` §5.1 (`schemaVersion`, `catalogId`, `catalogName`, `updatedAt`, `games[]`, `mods[]`, `UnsupportedStrategy bool` JSON-serialized for frontend).
- `internal/catalog/validate.go`: `Validate(c *Catalog) error` implementing schema gate (`== 1`, `> 1` returns `CodeSchemaUnsupported`), unique game/mod IDs, gameId existence, HTTPS `download.url`, optional 64-hex `download.sha256`, same-game `requires`, 3-color DFS acyclicity check, and marking unknown `install.type` as `UnsupportedStrategy = true`.
- `internal/catalog/client.go`: `Client.Fetch` enforces HTTPS (including redirects), reads valid cache (silently ignoring corrupt cache), sends `If-None-Match` unless `force` (which sends `Cache-Control: no-cache`), validates before atomic cache write, falls back to cache on network error (`Source: "cache"`), or returns `Source: "none"` on fresh offline launch. `Client.Meta()` returns `CatalogMeta`.
- `docs/catalog.example.json`: Complete valid sample catalog with `gtfo`, `repo`, `lethal-company` games and sample framework + plugin mods matching §5.1.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -v ./internal/errs/... ./internal/catalog/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/errs internal/catalog docs/catalog.example.json
git commit -m "feat: add structured AppError model and validated HTTPS catalog client"
```

---

### Task 3: Steam Multi-Library Auto-Detection

**Files:**
- Create: `internal/steam/vdf.go`
- Create: `internal/steam/steam.go`
- Create: `internal/steam/steam_test.go`

**Interfaces:**
- Consumes: `catalog.GameDetect`, `platform.ReadSteamRegistryPath`.
- Produces:
  - `steam.Node` (`Value string`, `Children map[string]*Node`), `steam.ParseVDF(r io.Reader) (*Node, error)`
  - `steam.DetectResult{Path string, Verified bool, Source string}` (`"appmanifest"|"folder-fallback"|"none"`)
  - `steam.Detector` (`NewDetector(steamRootFn func() (string, error)) *Detector`, `DefaultDetector() *Detector`):
    - `LibraryRoots() ([]string, error)`
    - `DetectGame(detect catalog.GameDetect) (DetectResult, error)`
    - `VerifyFolder(dir, executable string) bool`

- [ ] **Step 1: Write failing tests for VDF parser and multi-drive Steam detector**

In `internal/steam/steam_test.go`:
```go
func TestParseVDFModernLibraryFoldersAndACF(t *testing.T) {
	// Parse libraryfolders.vdf with escaped backslashes "D:\\SteamLibrary", comments, nested apps block
	// Parse appmanifest_493520.acf extracting AppState.installdir == "GTFO"
}

func TestDetectGameAcrossSecondaryLibraryViaACF(t *testing.T) {
	// Primary Steam root in TempDir/Steam, secondary library in TempDir/DriveD/SteamLibrary
	// Write libraryfolders.vdf pointing to both, appmanifest_3241660.acf with installdir "REPO", and REPO.exe
	// DetectGame -> Verified == true, Source == "appmanifest", Path == <secondary>/steamapps/common/REPO
}

func TestDetectGameFolderFallbackAndMissingExe(t *testing.T) {
	// No appmanifest, folder steamapps/common/Lethal Company with Lethal Company.exe -> Source == "folder-fallback", Verified == true
	// Same folder without exe -> Verified == false
}

func TestDetectGameLegacyLibraryFoldersFormat(t *testing.T) {
	// Legacy VDF where key "1" maps directly to string path "E:\\Games\\Steam"
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/steam/...`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/steam/vdf.go` and `internal/steam/steam.go`**

- `vdf.go`: Lightweight scanner handling quoted strings with `\\` and `\"` escapes, `{` / `}` block nesting, `//` line comments, and case-insensitive key lookup helper `Get(keys ...string) (*Node, bool)`.
- `steam.go`: `DefaultDetector()` wraps `platform.ReadSteamRegistryPath()` with fallback `C:\Program Files (x86)\Steam`. `LibraryRoots()` parses `<steamRoot>/steamapps/libraryfolders.vdf`, collects both modern `"path"` child entries and legacy string values, cleans and deduplicates roots (always including `steamRoot`). `DetectGame` checks `appmanifest_<appId>.acf` across all roots first, then `<root>/steamapps/common/<steamFolderName>`, verifying `<dir>/<executable>` is a regular file.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -v ./internal/steam/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/steam
git commit -m "feat: implement zero-dep VDF/ACF parser and multi-drive Steam detector"
```

---

### Task 4: Streaming HTTPS Downloader & Safe Immutable Vault Extractor

**Files:**
- Create: `internal/download/downloader.go`
- Create: `internal/download/downloader_test.go`
- Create: `internal/vault/glob.go`
- Create: `internal/vault/vault.go`
- Create: `internal/vault/vault_test.go`

**Interfaces:**
- Consumes: `config.UserAgent`, `errs`, `catalog.ModInstall`.
- Produces:
  - `download.Progress{ModID string, BytesDownloaded int64, TotalBytes int64, Percent float64, SpeedBytesPerSec float64, ETASeconds float64}`
  - `download.Downloader` (`New(httpClient *http.Client, userAgent string) *Downloader`):
    - `Download(ctx context.Context, modID, rawURL, destPath, expectedSHA256 string, onProgress func(Progress)) (int64, string, error)`
    - `Cancel(modID string) bool`
    - `HasActive() bool`
  - `vault.ExtractLimits{MaxFiles int, MaxFileSize int64, MaxTotalSize int64}` (defaults: `5000`, `512<<20`, `2<<30`)
  - `vault.StagedFile{RelPath string, SHA256 string, Size int64, Preserve bool}`
  - `vault.MatchGlob(pattern, relPath string) bool` (case-insensitive, supports `*` and `**`)
  - `vault.NormalizeRelPath(p string) (string, error)` (forward-slash normalized, rejects empty, absolute, drive-letter, `..`)
  - `vault.Vault` (`New(rootDir string, limits ExtractLimits) *Vault`):
    - `ModVersionDir(gameID, modID, version string) string`, `ModDir(gameID, modID string) string`, `Root() string`
    - `StageFile(gameID, modID, version, srcFile string, install catalog.ModInstall, defaultFilename string) ([]StagedFile, error)`
    - `StageArchive(gameID, modID, version, zipPath string, install catalog.ModInstall) ([]StagedFile, error)`
    - `RemoveVersion(gameID, modID, version string) error`, `RemoveMod(gameID, modID string) error`

- [ ] **Step 1: Write failing tests for `internal/download` and `internal/vault`**

In `internal/download/downloader_test.go`:
```go
func TestDownloadStreamsProgressAndVerifiesSHA256(t *testing.T) {
	// TLS server serving payload; assert bytes, sha256, final progress == 100%, dest exists, no .part left
}

func TestDownloadSHA256MismatchDeletesPartAndReturnsCode(t *testing.T) {
	// Wrong expectedSHA256 -> errs.CodeSHA256Mismatch, dest and .part absent
}

func TestDownloadCancelCleansUpPartFile(t *testing.T) {
	// Slow TLS handler; call Cancel(modID) mid-stream -> errs.CodeCancelled, no .part left
}

func TestDownloadRejectsHTTPAndHTTPSDowngradeRedirect(t *testing.T) {
	// http:// URL rejected; TLS server redirecting to http:// rejected
}
```

In `internal/vault/vault_test.go`:
```go
func TestStageArchiveStripPrefixFilterAndPreservePaths(t *testing.T) {
	// Zip contains manifest.json, README.md, icon.png,
	// BepInExPack_GTFO/doorstop_config.ini, BepInExPack_GTFO/BepInEx/config/Core.cfg, BepInExPack_GTFO/BepInEx/core/BepInEx.dll
	// stripPrefix: "BepInExPack_GTFO", preservePaths: ["doorstop_config.ini"]
	// Assert ONLY the 3 files under BepInExPack_GTFO/ are staged (root metadata ignored)
	// Assert doorstop_config.ini and BepInEx/config/Core.cfg have Preserve == true, core DLL Preserve == false
}

func TestMatchGlobCaseInsensitiveAndMixedSlashes(t *testing.T) {
	// Review Focus #1: MatchGlob("BepInEx/config/**", "bepinex\\Config\\Sub\\Mod.cfg") == true
}

func TestStageArchiveRejectsZipSlipBackslashAndSymlinks(t *testing.T) {
	// Review Focus #4: "../evil.dll", "..\\evil.dll", "C:/evil.dll", and ModeSymlink entry -> all rejected, vault version dir not left behind
}

func TestStageArchiveEnforcesEntryFileAndTotalCapsOnActualBytes(t *testing.T) {
	// Review Focus #4: Limits{MaxFiles: 2, MaxFileSize: 100, MaxTotalSize: 150}
	// Test >2 entries fails, >100 byte single file fails, >150 total bytes fails (measured via LimitReader on actual decompressed stream)
}

func TestStageFileTargetDirAndTargetName(t *testing.T) {
	// Stage BetterHUD.dll into BepInEx/plugins/BetterHUD with optional targetName override
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/download/... ./internal/vault/...`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/download` and `internal/vault`**

- `internal/download/downloader.go`: Enforce `https://` on URL and in `CheckRedirect`; stream into `destPath+".part"` with `io.MultiWriter(file, sha256Hash)`; throttle `onProgress` to every 100ms plus final emit; register/unregister cancel func per `modID` under `sync.Mutex`; rename `.part` to `destPath` after digest check.
- `internal/vault/glob.go`: `NormalizeRelPath` converts `\` to `/`, rejects leading `/`, Windows drive letters (`[A-Za-z]:`), empty segments, and `..` segments. `MatchGlob(pattern, relPath)` normalizes both to lowercase `/` paths and matches `**` (0+ segments) and `*` (single segment) recursively/DP.
- `internal/vault/vault.go`: Extract into a temp sibling dir `<modDir>/.staging-<rand>`, then atomically replace `ModVersionDir` after all entries succeed (remove staging dir on any error). Enforce `stripPrefix` in **filter mode** (skip entries outside `<prefix>/`), `exclude` globs, `ModeSymlink` rejection, `MaxFiles`, `MaxFileSize` via `io.LimitReader(rc, limits.MaxFileSize+1)`, and `MaxTotalSize` running sum. Mark `Preserve: true` when matching any `install.PreservePaths` or built-in `"BepInEx/config/**"`.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -race -v ./internal/download/... ./internal/vault/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/download internal/vault
git commit -m "feat: add streaming HTTPS downloader and safe immutable vault extractor"
```

---

### Task 5: State Store & Managed Toggle Engine — Core (Install, Enable, Disable)

**Files:**
- Create: `internal/state/state.go`
- Create: `internal/state/state_test.go`
- Create: `internal/deploy/engine.go`
- Create: `internal/deploy/deploy_core_test.go`

**Interfaces:**
- Consumes: `config.Store`, `config.WriteFileAtomic`, `catalog`, `steam.Detector`, `download.Downloader`, `vault.Vault`, `errs`.
- Produces:
  - `state.State`, `state.GameState`, `state.InstalledMod`, `state.DeployedFile`, `state.BackupEntry`
  - `state.NormalizePathKey(relPath string) string` (lowercase forward-slash key for Windows case-insensitive maps)
  - `state.BackupFilename(relPath string) string` (`<sha256-of-normalized-relpath>.bak`)
  - `state.Store` (`NewStore(path string) *Store`): `Load() (*State, error)`, `Save(s *State) error`
  - `deploy.OpProgress{GameID, ModID, Stage, Percent, Message}`, `deploy.InstallResult{Installed []string, Notices []string}`
  - `deploy.Engine` (`NewEngine(cfgStore *config.Store, stateStore *state.Store, dl *download.Downloader, steamDet *steam.Detector, onEvent func(name string, payload any)) *Engine`):
    - `InstallMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) (InstallResult, error)`
    - `EnableMod(ctx context.Context, gameID, modID string, enableDeps bool) ([]string, error)`
    - `DisableMod(ctx context.Context, gameID, modID string, cascade bool) ([]string, error)`
    - `CancelOperation(modID string) bool`

- [ ] **Step 1: Write failing tests for `internal/state` and core deploy operations**

In `internal/state/state_test.go`: assert missing `state.json` loads empty initialized `State{SchemaVersion: 1, Games: map}`, save/load round-trips atomically, `BackupFilename("BepInEx/Config/A.cfg") == BackupFilename("bepinex\\config\\a.cfg")`.

In `internal/deploy/deploy_core_test.go`:
```go
func TestInstallDiamondDependencyGraphInstallsSharedDepOnce(t *testing.T) {
	// Review Focus #5: mod A requires B & C; B & C require D (framework)
	// InstallMod(game, A) installs in valid topo order [D, B, C, A] (D downloaded & deployed once), all Enabled == true
}

func TestInstallCollisionCaseInsensitiveAbortsWithoutMutatingGame(t *testing.T) {
	// Review Focus #1: mod1 enabled owns "BepInEx/plugins/HUD.dll"; mod2 stages "bepinex/plugins/hud.dll"
	// InstallMod(game, mod2) returns errs.CodeConflict with mod1 ID + path; game dir and state.json unchanged
}

func TestInstallBackupAndDisableRestoreByteForByte(t *testing.T) {
	// Pre-existing unowned "winhttp.dll" in game dir; install framework overwriting it -> backup created in backups/<game>/
	// DisableMod removes mod files, prunes empty created dirs, restores original winhttp.dll byte-for-byte, deletes .bak
	// Vault dir stays intact; EnableMod re-deploys offline (no HTTP server needed)
}

func TestConfigPreservationUntrackedAndUserEditedSurviveDisableEnable(t *testing.T) {
	// Deploy mod with preserved "BepInEx/config/mod.cfg"; user edits mod.cfg AND runtime creates untracked "BepInEx/config/user.cfg"
	// DisableMod leaves BOTH files intact; EnableMod does NOT overwrite edited mod.cfg
}

func TestDisableTransitiveDependentsRequiresCascadeThenUndeploysReverseOrder(t *testing.T) {
	// Review Focus #5: chain Framework -> Lib -> Plugin (all enabled)
	// DisableMod(Framework, cascade=false) -> errs.CodeDependents listing BOTH Lib and Plugin
	// DisableMod(Framework, cascade=true) -> disables Plugin, Lib, Framework cleanly
}

func TestEnableWithDisabledDepReturnsMissingDepsUnlessFlagSet(t *testing.T) {
	// Framework & Plugin disabled -> EnableMod(Plugin, false) -> errs.CodeMissingDeps
	// EnableMod(Plugin, true) -> enables Framework then Plugin
}

func TestInstallFrameworkIntoUnmanagedBepInExReturnsNotice(t *testing.T) {
	// Pre-existing unmanaged BepInEx/core/old.dll -> InstallMod succeeds with backup + non-empty InstallResult.Notices
}

func TestInstallMidCopyFailureRollsBackPartialWrites(t *testing.T) {
	// Review Focus #2: make destination subdir a read-only file collision so 2nd file write fails
	// Assert 1st copied file is rolled back, backup restored, state.json untouched
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/state/... ./internal/deploy/...`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/state/state.go` and `internal/deploy/engine.go`**

- `internal/state/state.go`: Implement `State`, `GameState`, `InstalledMod`, `DeployedFile`, `BackupEntry`, `NormalizePathKey`, `BackupFilename`, and atomic `Store`.
- `internal/deploy/engine.go`:
  - Per-`gameId` mutex map (`lockGame(gameID) func()`), `activeOps atomic.Int32`, helper `vaultFor(cfg)` constructing `vault.Vault` for current `cfgStore.VaultDir(cfg)`.
  - `InstallMod`: verifies game folder + exe (`CodeGameExeMissing`), rejects `UnsupportedStrategy`, computes deduplicated topological plan `[deps..., target]`, detects unmanaged `BepInEx/` before deploying framework, downloads & stages missing mods, checks case-insensitive path collisions against other enabled mods (`CodeConflict`), copy-deploys with rollback slice on write error, backs up pre-existing unowned files, commits `state.json`, emits `mod:op` and `state:changed`.
  - `DisableMod`: finds all transitive enabled dependents, enforces `cascade` (`CodeDependents`), undeploys in reverse topo order applying Config Preservation Rule 2 (hash-check `Preserve` files against `DeployedFile.SHA256`), prunes empty dirs up to (never including) game root, restores unshared backups and removes `.bak` blobs.
  - `EnableMod`: resolves transitive required deps, returns `CodeMissingDeps` if missing or disabled with `!enableDeps`, checks collisions, deploys from vault without clobbering user-edited preserved configs.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -race -v ./internal/state/... ./internal/deploy/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/state internal/deploy/engine.go internal/deploy/deploy_core_test.go
git commit -m "feat: add atomic state store and Managed Toggle install/enable/disable engine"
```

---

### Task 6: Deploy Lifecycle Part 2 (Update, Uninstall, Reconcile/Repair, Storage & Folder Switch)

**Files:**
- Create: `internal/deploy/lifecycle.go`
- Create: `internal/deploy/reconcile.go`
- Create: `internal/deploy/storage.go`
- Create: `internal/deploy/deploy_lifecycle_test.go`

**Interfaces:**
- Consumes: `Engine` internals from Task 5, `config.Store`, `state.Store`, `vault.Vault`, `catalog.Catalog`, `steam.Detector`.
- Produces (methods on `*deploy.Engine`):
  - `UpdateMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) error`
  - `UpdateAll(ctx context.Context, cat *catalog.Catalog, gameID string) (UpdateAllResult, error)` (`Updated []string`, `Failed map[string]*errs.AppError`)
  - `UninstallMod(ctx context.Context, gameID, modID string, cascade, removeModifiedConfigs bool) ([]string, error)`
  - `ReconcileGame(gameID string) (*state.GameState, error)`
  - `VerifyModIntegrity(gameID, modID string) (VerifyResult, error)` (`OK bool`, `Missing []string`, `Corrupted []string`, `VaultMissing bool`, `ModifiedConfigs []string`)
  - `RepairMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) error`
  - `SetGameFolder(gameID, path string) error`, `ResetGameFolder(gameID string) error`
  - `SetVaultRoot(ctx context.Context, newRoot string) error`
  - `GetStorageStats() (StorageStats, error)` (`VaultBytes, BackupBytes, OrphanBytes int64`, `VaultRoot string`), `ClearOrphanCache() (int64, error)`

- [ ] **Step 1: Write failing tests in `internal/deploy/deploy_lifecycle_test.go`**

```go
func TestUpdateModStagesBeforeSwappingAndPreservesStateAndConfigs(t *testing.T) {
	// 1) Failed download (bad sha256 / 500) leaves v1.0.0 enabled & intact on disk
	// 2) Valid v1.1.0 update preserves user-edited preserved config, removes old-only files, restores old-only backup, removes old vault v1.0.0 dir
	// 3) Disabled mod update swaps version & vault dir WITHOUT deploying to game dir
}

func TestUpdateAllUsesExactStringInequalityAndTopoOrder(t *testing.T) {
	// Non-SemVer version "5.4.2100" -> catalog "5.4.2000" (rollback) triggers update; framework updates before plugin
}

func TestUninstallCascadeAndModifiedConfigOption(t *testing.T) {
	// Review Focus #5: transitive dependents require cascade=true
	// Uninstall with removeModifiedConfigs=false keeps user-edited BepInEx/config/mod.cfg, deletes vault/<game>/<mod> and state entry
	// Uninstall with removeModifiedConfigs=true deletes modified config too
}

func TestReconcileFastDriftCheckVerifyAndRepairFromVaultOrRedownload(t *testing.T) {
	// Editing preserved config -> ReconcileGame still Status == "ok"
	// Deleting non-preserved DLL -> ReconcileGame sets Status == "drifted"
	// VerifyModIntegrity reports Missing/Corrupted + ModifiedConfigs
	// RepairMod restores from vault (and re-downloads if vault dir was deleted) -> Status == "ok"
}

func TestSetGameFolderBlocksWhenModsEnabled(t *testing.T) {
	// With enabled mod -> SetGameFolder / ResetGameFolder returns errs.CodeEnabledModsExist
	// After DisableMod -> SetGameFolder succeeds and updates config.json + DeployedRoot
}

func TestSetVaultRootMigratesAndClearsOrphans(t *testing.T) {
	// Migrates vault & backups to new TempDir, verifies byte/file count, updates config.json, removes old dirs
	// Blocks with errs.CodeBusy when activeOps > 0
	// ClearOrphanCache removes unreferenced vault version dirs & stray .bak files, leaving active files untouched
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/deploy/...`
Expected: FAIL.

- [ ] **Step 3: Implement `lifecycle.go`, `reconcile.go`, and `storage.go`**

- `lifecycle.go`:
  - `UpdateMod`: stage new version into vault first; if enabled, check collisions against *other* enabled mods, undeploy old files (preserving modified configs; restoring backups only for paths absent from new version), deploy new files, commit `state.json`, delete old vault version dir. If disabled, update manifest/version and swap vault dir without touching game folder. If undeploy fails on a locked file, abort cleanly without corrupting `state.json` (Review Focus #2).
  - `UpdateAll`: collect installed mods in `cat` with `catMod.Version != installed.Version`, sort topologically, invoke `UpdateMod` for each.
  - `UninstallMod`: transitive dependent check across installed mods (`CodeDependents` if `!cascade`), reverse-topo undeploy respecting `removeModifiedConfigs`, remove `vault/<gameID>/<modID>/`, delete from `state.json`.
- `reconcile.go`:
  - `ReconcileGame`: fast `os.Stat` check (vault dir + non-preserved deployed file existence & size), persists updated `Status` only if changed.
  - `VerifyModIntegrity`: full SHA-256 check of vault + deployed files, lists `ModifiedConfigs` separately.
  - `RepairMod`: re-downloads/stages if vault missing, re-copies missing/corrupted non-preserved files, resets `Status = "ok"`.
- `storage.go`:
  - `SetGameFolder` / `ResetGameFolder`: guard `CodeEnabledModsExist` when any mod enabled under a different `DeployedRoot`.
  - `SetVaultRoot`: reject with `CodeBusy` if `activeOps.Load() > 0 || downloader.HasActive()`; copy `vault` & `backups` emitting `storage:migrate` events, verify file count & bytes, save `config.json`, remove old dirs.
  - `GetStorageStats` & `ClearOrphanCache`: walk vault/backups, classify referenced vs orphan entries, delete only orphans.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -race -v ./internal/deploy/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/deploy
git commit -m "feat: add update, uninstall, reconcile/repair, folder guard, and vault migration"
```

---

### Task 7: Windows Self-Updater

**Files:**
- Create: `internal/updater/updater.go`
- Create: `internal/updater/updater_test.go`

**Interfaces:**
- Consumes: `config.AppVersion`, `config.UserAgent`, `download.Downloader`, `errs`, `platform.LaunchSwapScript`.
- Produces:
  - `updater.ReleaseAPIURL = "https://api.github.com/repos/renreirin/Rainstaller/releases/latest"`
  - `updater.UpdateInfo{CurrentVersion, LatestVersion string, HasUpdate bool, ReleaseURL, Notes, ExeURL, SHA256URL, PublishedAt string}`
  - `updater.CompareVersions(current, latest string) int`
  - `updater.GenerateSwapScript(pid int, targetExe, stagedExe string) string`
  - `updater.Updater` (`New(httpClient *http.Client, apiURL, currentVersion, userAgent string, launchFn func(string) error) *Updater`):
    - `Check(ctx context.Context) (UpdateInfo, error)`
    - `Apply(ctx context.Context, exeURL, sha256URL, currentExePath string, onProgress func(download.Progress)) (string, error)`

- [ ] **Step 1: Write failing tests in `internal/updater/updater_test.go`**

```go
func TestCompareVersions(t *testing.T) {
	// ("0.1.0", "v0.2.0") < 0; ("v0.1.0", "0.1.0") == 0; ("0.10.0", "0.2.0") > 0
}

func TestCheckReleaseParsesAssetsAndSkipsDraftPrerelease(t *testing.T) {
	// TLS mock GitHub API returning v0.2.0 with Rainstaller.exe + Rainstaller.exe.sha256 -> HasUpdate == true
	// Draft or prerelease response -> HasUpdate == false
}

func TestApplyVerifiesSHA256AndGeneratesSwapScript(t *testing.T) {
	// TLS server serving fake exe + matching "<hash>  Rainstaller.exe"
	// Mock launchFn captures script path -> verify script references PID, targetExe, stagedExe, and relaunches targetExe
	// Wrong hash -> errs.CodeSHA256Mismatch, launchFn NOT called, staged exe deleted
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/updater/...`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/updater/updater.go`**

Implement `CompareVersions`, `Check` (HTTPS enforced, `Accept: application/vnd.github+json`, skips draft/prerelease, extracts `Rainstaller.exe` & `Rainstaller.exe.sha256` HTTPS asset URLs), `GenerateSwapScript` (Windows `.cmd` loop waiting for `tasklist /FI "PID eq <pid>"` to exit, `move /Y` with retries, `start "" "<targetExe>"`, self-delete), and `Apply` (downloads `.sha256`, extracts 64-hex hash, streams exe with `download.Downloader` verifying SHA-256 strictly, writes `.cmd` to temp dir, calls `launchFn`).

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -race -v ./internal/updater/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/updater
git commit -m "feat: add GitHub Releases self-updater with SHA-256 verification"
```

---

### Task 8: Wails Backend Facade & Application Entrypoint

**Files:**
- Create: `main.go`
- Create: `app.go`
- Create: `app_test.go`

**Interfaces:**
- Consumes: All `internal/*` packages, `github.com/wailsapp/wails/v2`.
- Produces (Wails-bound methods on `*App` matching `docs/design.md` §6.3):
  - Catalog: `FetchCatalog(force bool) (catalog.FetchResult, error)`, `GetCatalogMeta() (catalog.CatalogMeta, error)`
  - Games: `DetectGameFolder(gameID string) (steam.DetectResult, error)`, `SetGameFolder(gameID, path string) error`, `ResetGameFolder(gameID string) error`, `ChooseFolder(title string) (string, error)`, `OpenFolder(path string) error`, `VerifyGameFolder(gameID string) (bool, error)`
  - Mods: `GetGameState(gameID string) (*state.GameState, error)`, `InstallMod(gameID, modID string) (deploy.InstallResult, error)`, `CancelOperation(modID string) bool`, `EnableMod(gameID, modID string, cascade bool) ([]string, error)`, `DisableMod(gameID, modID string, cascade bool) ([]string, error)`, `UpdateMod(gameID, modID string) error`, `UpdateAll(gameID string) (deploy.UpdateAllResult, error)`, `UninstallMod(gameID, modID string, cascade, removeModifiedConfigs bool) ([]string, error)`, `VerifyModIntegrity(gameID, modID string) (deploy.VerifyResult, error)`, `RepairMod(gameID, modID string) error`
  - Settings: `GetSettings() (config.Config, error)`, `UpdateSettings(patch config.ConfigPatch) (config.Config, error)`, `SetVaultRoot(path string) error`, `GetStorageStats() (deploy.StorageStats, error)`, `ClearOrphanCache() (int64, error)`
  - Updater: `GetAppVersion() string`, `CheckForUpdate() (updater.UpdateInfo, error)`, `ApplyAppUpdate(exeURL, sha256URL string) error`
  - Events emitted: `catalog:source`, `download:progress`, `mod:op`, `state:changed`, `storage:migrate`, `appupdate:progress`.

- [ ] **Step 1: Write failing tests in `app_test.go`**

```go
func TestAppVersionAndSettingsRoundTrip(t *testing.T) {
	// newAppWithStore(t.TempDir()) -> GetAppVersion() == "0.1.0", GetSettings/UpdateSettings work
}

func TestAppFetchCatalogEmitsSourceAndCachesLatest(t *testing.T) {
	// Wire mock emitter + TLS catalog server -> FetchCatalog(false) emits "catalog:source" with "remote"
}

func TestAppGetGameStateRunsFastReconcile(t *testing.T) {
	// Pre-populate state with enabled mod whose file is missing -> GetGameState returns mod Status == "drifted"
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `go test .`
Expected: FAIL.

- [ ] **Step 3: Implement `app.go` and `main.go`**

- `app.go`: Thin `App` struct holding `ctx`, `cfgStore`, `stateStore`, `catClient`, `steamDet`, `engine`, `updater`, `currentCatalog` (mutex-guarded), and injectable `emitFn func(name string, payload any)` (bound to `wailsruntime.EventsEmit` in `startup(ctx)`). Implement every method listed in Interfaces, calling `wailsruntime.OpenDirectoryDialog` in `ChooseFolder` and `wailsruntime.Quit` after `updater.Apply` succeeds in `ApplyAppUpdate`.
- `main.go`: `//go:embed all:frontend/dist` (`var assets embed.FS`), `wails.Run` with `Title: "Rainstaller"`, `Width: 1080`, `Height: 720`, `MinWidth: 880`, `MinHeight: 600`, `BackgroundColour: &options.RGBA{R: 255, G: 255, B: 255, A: 1}`, `OnStartup: app.startup`, `Bind: []interface{}{app}`. Add a placeholder `frontend/dist/.gitkeep` until Task 9 builds frontend assets so `go test .` compiles cleanly right now.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test -race -v ./...`
Expected: PASS across all Go packages.

- [ ] **Step 5: Commit**

```bash
git add main.go app.go app_test.go frontend/dist/.gitkeep
git commit -m "feat: wire Wails v2 entrypoint and thin Go binding facade"
```

---

### Task 9: Frontend Scaffold, Snowberry White Design System & `bits-ui` Primitives

**Files:**
- Create: `frontend/package.json`, `frontend/vite.config.ts`, `frontend/vitest.config.ts`, `frontend/tsconfig.json`, `frontend/index.html`, `frontend/src/main.ts`, `frontend/src/app.css`
- Create: `frontend/src/lib/components/ui/Switch.svelte`
- Create: `frontend/src/lib/components/ui/Dialog.svelte`
- Create: `frontend/src/lib/components/ui/Button.svelte`
- Create: `frontend/src/lib/components/ui/Badge.svelte`
- Create: `frontend/src/lib/components/ui/Tooltip.svelte`
- Create: `frontend/src/lib/components/ui/Input.svelte`
- Create: `frontend/src/lib/components/ui/ui.test.ts`

**Interfaces:**
- Consumes: `DESIGN.md` tokens & specs.
- Produces:
  - CSS variables in `app.css` (`--bg-canvas`, `--bg-sidebar`, `--bg-subtle`, `--bg-elevated`, `--brand-soft`, `--brand-soft-hover`, `--brand`, `--brand-hover`, `--brand-foreground`, `--text-primary`, `--text-secondary`, `--text-muted`, `--border`, `--border-strong`, `--success`/`--success-soft`, `--warning`/`--warning-soft`, `--danger`/`--danger-soft`, `--shadow-elevated`).
  - `Switch.svelte` (`checked: boolean`, `disabled?: boolean`, `busy?: boolean`, `ariaLabel: string`, `onCheckedChange: (v: boolean) => void`)
  - `Dialog.svelte` (`open: boolean`, `title: string`, `description?: string`, `onOpenChange: (v: boolean) => void`, snippet `children`, snippet `footer`)
  - `Button.svelte` (`variant?: 'primary'|'secondary'|'ghost'|'danger'`, `size?: 'sm'|'md'`, `disabled?: boolean`, `onclick?: ...`)
  - `Badge.svelte` (`tone?: 'neutral'|'brand'|'success'|'warning'|'danger'`)
  - `Tooltip.svelte` (`text: string`, snippet `children`)
  - `Input.svelte` (`value: string` bindable, `placeholder?: string`, `inputEl?: HTMLInputElement` bindable)

- [ ] **Step 1: Initialize frontend workspace and install dependencies**

Create `frontend/package.json` with scripts (`dev`, `build`, `test`, `check`), Vite, `@sveltejs/vite-plugin-svelte`, `svelte@^5`, `typescript`, `svelte-check`, `tailwindcss@^4`, `@tailwindcss/vite`, `bits-ui`, `@lucide/svelte`, `@fontsource-variable/geist`, `@fontsource-variable/geist-mono`, `vitest`, `@testing-library/svelte`, `@testing-library/jest-dom`, `jsdom`. Create `vite.config.ts`, `vitest.config.ts` (`environment: 'jsdom'`, `resolve.conditions: ['browser']`), `tsconfig.json`, and `index.html` (with pre-paint script setting `document.documentElement.dataset.theme` from `localStorage.getItem('rainstaller.theme')` to prevent flash). Run `pnpm install` inside `frontend/`.

- [ ] **Step 2: Write failing UI primitive tests**

In `frontend/src/lib/components/ui/ui.test.ts`:
```ts
it('Switch toggles via click and ignores clicks when busy/disabled', async () => { /* ... */ });
it('Dialog renders title/content when open and closes on Escape', async () => { /* ... */ });
it('Button applies primary/danger variants and forwards onclick', async () => { /* ... */ });
```

- [ ] **Step 3: Run tests to verify failure**

Run: `pnpm --dir frontend test -- --run src/lib/components/ui/ui.test.ts`
Expected: FAIL.

- [ ] **Step 4: Implement `app.css`, `main.ts`, and `ui/*.svelte`**

- `app.css`: Import `@fontsource-variable/geist`, `@fontsource-variable/geist-mono`, and `tailwindcss`; define exact Light Mode (Snowberry White `#e6fffc`) and `[data-theme="dark"]` token tables from `DESIGN.md` §2; typography scale & `.tabular-nums`; custom thin scrollbars; `user-select: none` default with `.selectable { user-select: text }`; `2px solid var(--brand)` `:focus-visible`; `@media (prefers-reduced-motion: reduce)` override.
- `Switch.svelte`: `bits-ui` `Switch.Root` (`36×20px` pill, `150ms cubic-bezier(0.2, 0.8, 0.2, 1)` thumb glide, subtle pulse when `busy`).
- `Dialog.svelte`: `bits-ui` `Dialog` with `scale={{ start: 0.96, duration: 160 }}` + `fade`, `--bg-elevated`, `--shadow-elevated`.
- `Button.svelte`, `Badge.svelte`, `Tooltip.svelte`, `Input.svelte`: crisp Modern Minimalist styling (`6px`/`8px` radii, hairline borders).

- [ ] **Step 5: Run tests and build check**

Run: `pnpm --dir frontend test -- --run src/lib/components/ui/ui.test.ts`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add frontend/package.json frontend/pnpm-lock.yaml frontend/vite.config.ts frontend/vitest.config.ts frontend/tsconfig.json frontend/index.html frontend/src/main.ts frontend/src/app.css frontend/src/lib/components/ui
git commit -m "feat: scaffold Svelte 5 frontend, Snowberry White tokens, and bits-ui primitives"
```

---

### Task 10: Typed Wails Bridge & Svelte 5 Runes Stores

**Files:**
- Create: `frontend/src/lib/types/models.ts`
- Create: `frontend/src/lib/api/bridge.ts`
- Create: `frontend/src/lib/stores/catalog.svelte.ts`
- Create: `frontend/src/lib/stores/workspace.svelte.ts`
- Create: `frontend/src/lib/stores/settings.svelte.ts`
- Create: `frontend/src/lib/stores/mods.svelte.ts`
- Create: `frontend/src/lib/stores/updater.svelte.ts`
- Create: `frontend/src/lib/stores/stores.test.ts`

**Interfaces:**
- Consumes: Wails runtime `window.go.main.App` & `window.runtime.EventsOn`, `app.go` method names & `RAINSTALLER_ERR:<json>` format.
- Produces:
  - `models.ts`: `Catalog`, `Game`, `Mod`, `GameState`, `InstalledMod`, `DeployedFile`, `AppSettings`, `StorageStats`, `UpdateInfo`, `DownloadProgress`, `ModOpEvent`, `AppError`, `MergedModItem`, `PendingDialog`.
  - `bridge.ts`: `api` object exposing typed async wrappers for every `app.go` method + `subscribeEvent<T>(name, cb) => () => void` + `parseAppError(err): AppError`.
  - Stores: `catalogStore`, `workspaceStore`, `settingsStore`, `modsStore`, `updaterStore` (plus factory/reset helpers for clean unit tests).

- [ ] **Step 1: Write failing store & bridge tests**

In `frontend/src/lib/stores/stores.test.ts`:
```ts
it('parseAppError decodes RAINSTALLER_ERR JSON envelope into typed AppError', () => { /* ... */ });
it('catalogStore falls back to cached catalog with offline banner and preserves cache on error', async () => { /* ... */ });
it('modsStore.getMergedMods unions catalog and state, marks unlisted mods, and detects non-SemVer updates via string inequality', () => {
	// installed "5.4.2100" vs catalog "5.4.2000" -> hasUpdate: true
	// installed mod absent from catalog -> unlisted: true
});
it('modsStore routes ERR_DEPENDENTS, ERR_MISSING_DEPS, ERR_CONFLICT into PendingDialog state', async () => { /* ... */ });
it('settingsStore applies data-theme for light, dark, and system preference', async () => { /* ... */ });
```

- [ ] **Step 2: Run tests to verify failure**

Run: `pnpm --dir frontend test -- --run src/lib/stores/stores.test.ts`
Expected: FAIL.

- [ ] **Step 3: Implement `models.ts`, `bridge.ts`, and the 5 Runes stores**

- `bridge.ts`: Typed wrappers calling `window.go.main.App.*`, catching errors through `parseAppError`, and safe `EventsOn` subscription returning unsubscribe functions.
- `catalog.svelte.ts`: `load(force)`, tracks `catalog`, `source` (`remote`|`cache`|`none`), `loading`, `offlineError`, `schemaError`.
- `workspace.svelte.ts`: `view` (`game`|`settings`), `selectedGameId`, `filter` (`all`|`installed`|`updates`), `searchQuery`, `drawerModId`, `openDrawer(modId)`, `closeDrawer()`.
- `settings.svelte.ts`: `load()`, `setTheme(theme)`, `setGameFolder(gameId, path)` (catching `ERR_ENABLED_MODS_EXIST` to open folder-switch dialog), `resetGameFolder(gameId)`, `setVaultRoot(path)`, `loadStorageStats()`, `clearOrphanCache()`, reactive `matchMedia` listener for `"system"`.
- `mods.svelte.ts`: Per-game `GameState` map, `getMergedMods(gameId)` computing catalog ∪ state union, `activeDownloads` & `activeOps` maps (updated by Wails events), `pendingDialog` state for `ActionDialog`, actions (`install`, `cancel`, `toggle`, `confirmCascadeDisable`, `confirmEnableWithDeps`, `update`, `updateAll`, `requestUninstall`, `confirmUninstall`, `verify`, `repair`, `disableAllAndSwitchFolder`).
- `updater.svelte.ts`: `init()`, `check()`, `apply()`, `progress`.

- [ ] **Step 4: Run tests to verify pass**

Run: `pnpm --dir frontend test -- --run src/lib/stores/stores.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add frontend/src/lib/types frontend/src/lib/api frontend/src/lib/stores
git commit -m "feat: add typed Wails bridge and Svelte 5 Runes stores"
```

---

### Task 11: Main Shell Components — Sidebar, GameHeader, ModToolbar & ModRow

**Files:**
- Create: `frontend/src/lib/components/Sidebar.svelte`
- Create: `frontend/src/lib/components/GameHeader.svelte`
- Create: `frontend/src/lib/components/ModToolbar.svelte`
- Create: `frontend/src/lib/components/ModRow.svelte`
- Create: `frontend/src/lib/components/ModRow.test.ts`

**Interfaces:**
- Consumes: `ui/*` primitives, `stores/*`, `models.ts`, `@lucide/svelte` (`strokeWidth={1.75}`).
- Produces:
  - `Sidebar.svelte`: `220px` fixed left nav (`Rainstaller` header, `GAMES` list with installed/update counts & Snowberry White active pill, reserved extension area for future Tools, active download summary pill in footer, Settings item + version).
  - `GameHeader.svelte`: `64px` sticky header (Game title, interactive verified/missing Game Folder chip with open-in-Explorer & folder picker trigger, Refresh button, conditional `Update All (N)` button).
  - `ModToolbar.svelte`: Segmented filter (`All` / `Installed` / `Updates` with counts) + Search input (exposes `focusSearch()`).
  - `ModRow.svelte`: `~60px` scannable row (`item: MergedModItem`, `selected: boolean`, `onSelect`, `onInstall`, `onToggle`, `onUpdate`, `onRepair`, `onCancel`).

- [ ] **Step 1: Write failing component tests in `frontend/src/lib/components/ModRow.test.ts`**

```ts
it('renders Install button for uninstalled mod and triggers onInstall without opening drawer', async () => { /* ... */ });
it('renders Toggle Switch and Update button when installed with update available', async () => { /* ... */ });
it('renders Drifted badge + Repair action and Unlisted badge for removed catalog mods', async () => { /* ... */ });
it('renders "Requires a newer version of Rainstaller" and disables install for unsupportedStrategy', async () => { /* ... */ });
it('renders inline progress bar with tabular-nums percentage and Cancel button during download', async () => { /* ... */ });
```

- [ ] **Step 2: Run tests to verify failure**

Run: `pnpm --dir frontend test -- --run src/lib/components/ModRow.test.ts`
Expected: FAIL.

- [ ] **Step 3: Implement `Sidebar.svelte`, `GameHeader.svelte`, `ModToolbar.svelte`, and `ModRow.svelte`**

Follow `DESIGN.md` §4–§7 exact geometry, colors, typography, `strokeWidth={1.75}` icons, `stopPropagation` on row action controls so clicking Switch/Install doesn't toggle the drawer, and `slide={{ duration: 150, easing: cubicOut }}` for the `3px` flush bottom progress bar.

- [ ] **Step 4: Run tests to verify pass**

Run: `pnpm --dir frontend test -- --run src/lib/components/ModRow.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add frontend/src/lib/components/Sidebar.svelte frontend/src/lib/components/GameHeader.svelte frontend/src/lib/components/ModToolbar.svelte frontend/src/lib/components/ModRow.svelte frontend/src/lib/components/ModRow.test.ts
git commit -m "feat: add Sidebar, GameHeader, ModToolbar, and ModRow components"
```

---

### Task 12: ModDrawer, ActionDialog, SettingsView & App Shell

**Files:**
- Create: `frontend/src/lib/components/ModDrawer.svelte`
- Create: `frontend/src/lib/components/ActionDialog.svelte`
- Create: `frontend/src/lib/components/SettingsView.svelte`
- Create: `frontend/src/App.svelte`
- Create: `frontend/src/lib/components/ModDrawer.test.ts`
- Create: `frontend/src/lib/components/ActionDialog.test.ts`
- Create: `frontend/src/App.test.ts`

**Interfaces:**
- Consumes: All stores, `ui/*`, Task 11 components.
- Produces: Complete Rainstaller desktop UI matching `DESIGN.md` §4.3 & §6–§7 and `PRODUCT.md` Journeys 1–4.

- [ ] **Step 1: Write failing tests for `ModDrawer`, `ActionDialog`, and `App`**

In `ModDrawer.test.ts`:
- Renders mod metadata, clickable dependencies with live status dots (`Enabled`/`Disabled`/`Not Installed`), collapsible deployed files list with backup/preserved indicators, and Danger Zone (`Repair from Vault` & `Uninstall`).
- Clicking backdrop or Close button dismisses drawer.

In `ActionDialog.test.ts`:
- Dependent warning displays exact dependent names and invokes cascade confirm callback.
- File conflict displays exact colliding file path and owning mod name.
- Uninstall confirmation defaults `removeModifiedConfigs` checkbox to unchecked when modified configs are detected and passes checkbox value on confirm.
- Folder switch warning invokes "Disable mods & switch folder".

In `App.test.ts`:
- Renders calm empty offline state with Retry button when catalog `source === "none"`.
- Keyboard shortcuts: `Ctrl+,` switches to Settings, `Esc` closes drawer/dialog, `/` focuses search (ignored while typing inside an `<input>`), `Ctrl+1` jumps to first game, `Ctrl+R` triggers `catalogStore.load(true)`.

- [ ] **Step 2: Run tests to verify failure**

Run: `pnpm --dir frontend test -- --run src/lib/components/ModDrawer.test.ts src/lib/components/ActionDialog.test.ts src/App.test.ts`
Expected: FAIL.

- [ ] **Step 3: Implement `ModDrawer.svelte`, `ActionDialog.svelte`, `SettingsView.svelte`, and `App.svelte`**

- `ModDrawer.svelte`: `380px` right slide-over (`fly={{ x: 28, duration: 200, easing: cubicOut }}` + backdrop `fade={{ duration: 150 }}`, respecting `prefers-reduced-motion`), 6 hairline-separated sections from `DESIGN.md` §6.3, `selectable` on description/paths.
- `ActionDialog.svelte`: Renders all 6 structured dialog modes (`dependentDisable`, `missingDepsEnable`, `conflict`, `uninstallConfirm`, `folderSwitch`, `unmanagedNotice`).
- `SettingsView.svelte`: Appearance (`System` / `Light` / `Dark`), Game Folders list (auto-detect status, browse override, open in Explorer, reset), Storage (vault root path + migration progress, vault/backup/orphan breakdown, `Clear Orphan Cache`), Catalog Source (read-only URL + cache status + Refresh), About (`Rainstaller v0.1.0`, Check for Updates, Apply Update progress).
- `App.svelte`: Initializes settings/catalog/updater/event subscriptions on mount, renders `Sidebar` + `fade={{ duration: 120 }}` main workspace (with `animate:flip={{ duration: 180 }}` when filtered rows ≤ 60 and reduced motion off), offline cache banner, empty offline Retry screen, global keyboard listener, `ModDrawer`, and `ActionDialog`.

- [ ] **Step 4: Run tests to verify pass**

Run: `pnpm --dir frontend test -- --run`
Expected: PASS across all frontend unit & component tests.

- [ ] **Step 5: Commit**

```bash
git add frontend/src/lib/components/ModDrawer.svelte frontend/src/lib/components/ActionDialog.svelte frontend/src/lib/components/SettingsView.svelte frontend/src/App.svelte frontend/src/lib/components/ModDrawer.test.ts frontend/src/lib/components/ActionDialog.test.ts frontend/src/App.test.ts
git commit -m "feat: add ModDrawer, ActionDialog, SettingsView, and App shell"
```

---

### Task 13: Full Verification & Windows Production Build

**Files:**
- Modify: `frontend/src/lib/api/bridge.ts` (only if `wails build` reveals any binding signature mismatch)

**Interfaces:**
- Consumes: Complete Go backend + Svelte 5 frontend.
- Produces: Verified `build/bin/Rainstaller.exe` + green Go & Frontend test suites.

- [ ] **Step 1: Run frontend typecheck, tests, and production build**

Run: `pnpm --dir frontend run check; pnpm --dir frontend test -- --run; pnpm --dir frontend run build`
Expected: 0 TypeScript/Svelte errors, all Vitest tests PASS, `frontend/dist/` populated cleanly.

- [ ] **Step 2: Run full Go test suite with race detector**

Run: `go test -race -v ./...`
Expected: PASS across `app_test.go` and all 10 `internal/*` packages.

- [ ] **Step 3: Build production Windows binary with Wails v2**

Run: `wails build`
Expected: Exit 0, `build/bin/Rainstaller.exe` created (~12–15 MB single executable). Verify file exists and check size via `Get-Item build\bin\Rainstaller.exe | Select-Object Name, Length`.

- [ ] **Step 4: Commit any final adjustments (if any)**

Run `git status`; if any binding adjustments were made, commit them (`git commit -m "chore: verify Rainstaller v0.1.0 build and test suite"`). Ensure `frontend/dist/.gitkeep` remains tracked so fresh clones pass `go test ./...`.
