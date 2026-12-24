package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"sync"
	"testing"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
	"github.com/renreirin/Rainstaller/internal/steam"
	"github.com/renreirin/Rainstaller/internal/updater"
)

type emittedEvent struct {
	name    string
	payload any
}

func captureEvents(a *App) *[]emittedEvent {
	var (
		mu     sync.Mutex
		events []emittedEvent
	)
	a.mu.Lock()
	a.emitFn = func(name string, payload any) {
		mu.Lock()
		events = append(events, emittedEvent{name: name, payload: payload})
		mu.Unlock()
	}
	a.mu.Unlock()
	return &events
}

func testCatalog() *catalog.Catalog {
	return &catalog.Catalog{
		SchemaVersion: 1,
		CatalogID:     "test-cat",
		CatalogName:   "Test Catalog",
		UpdatedAt:     "2026-12-24T00:00:00Z",
		Games: []catalog.Game{
			{
				ID:   "gtfo",
				Name: "GTFO",
				Detect: catalog.GameDetect{
					SteamAppID:      493520,
					SteamFolderName: "GTFO",
					Executable:      "GTFO.exe",
				},
			},
		},
		Mods: []catalog.Mod{
			{
				ID:      "mod-a",
				GameID:  "gtfo",
				Name:    "Mod A",
				Summary: "Test mod",
				Version: "1.0.0",
				Role:    "plugin",
				Download: catalog.ModDownload{
					URL:      "https://example.com/mod-a.dll",
					Filename: "mod-a.dll",
				},
				Install: catalog.ModInstall{
					Type:      "file",
					TargetDir: "BepInEx/plugins",
				},
			},
		},
	}
}

func TestAppVersionAndSettingsRoundTrip(t *testing.T) {
	a := newAppWithStore(t.TempDir())

	if got := a.GetAppVersion(); got != config.AppVersion {
		t.Fatalf("GetAppVersion() = %q, want %q", got, config.AppVersion)
	}

	cfg, err := a.GetSettings()
	if err != nil {
		t.Fatalf("GetSettings() error: %v", err)
	}
	if cfg.Theme != "light" {
		t.Fatalf("default Theme = %q, want %q", cfg.Theme, "light")
	}

	dark := "dark"
	updated, err := a.UpdateSettings(config.ConfigPatch{Theme: &dark})
	if err != nil {
		t.Fatalf("UpdateSettings() error: %v", err)
	}
	if updated.Theme != "dark" {
		t.Fatalf("updated Theme = %q, want %q", updated.Theme, "dark")
	}

	reloaded, err := a.GetSettings()
	if err != nil {
		t.Fatalf("reloaded GetSettings() error: %v", err)
	}
	if reloaded.Theme != "dark" {
		t.Fatalf("reloaded Theme = %q, want %q", reloaded.Theme, "dark")
	}
}

func TestAppFetchCatalogEmitsSourceAndCachesLatest(t *testing.T) {
	dir := t.TempDir()
	cat := testCatalog()
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("ETag", `"v1"`)
		_ = json.NewEncoder(w).Encode(cat)
	}))
	defer srv.Close()

	a := newAppWithStore(dir)
	a.catClient = catalog.NewClient(srv.Client(), a.cfgStore.CatalogCachePath(), config.UserAgent)
	events := captureEvents(a)

	url := srv.URL + "/catalog.json"
	if _, err := a.UpdateSettings(config.ConfigPatch{CatalogURL: &url}); err != nil {
		t.Fatalf("UpdateSettings(CatalogURL) error: %v", err)
	}

	res, err := a.FetchCatalog(false)
	if err != nil {
		t.Fatalf("FetchCatalog(false) error: %v", err)
	}
	if res.Source != "remote" {
		t.Fatalf("FetchCatalog source = %q, want %q", res.Source, "remote")
	}
	if res.Catalog == nil || res.Catalog.CatalogID != "test-cat" {
		t.Fatalf("unexpected catalog: %+v", res.Catalog)
	}

	foundSource := false
	for _, ev := range *events {
		if ev.name == "catalog:source" && ev.payload == "remote" {
			foundSource = true
			break
		}
	}
	if !foundSource {
		t.Fatalf("expected catalog:source event with payload \"remote\", got %+v", *events)
	}

	meta, err := a.GetCatalogMeta()
	if err != nil {
		t.Fatalf("GetCatalogMeta() error: %v", err)
	}
	if meta.Source != "remote" || meta.GameCount != 1 || meta.ModCount != 1 {
		t.Fatalf("unexpected meta: %+v", meta)
	}

	// Fresh App instance (currentCatalog == nil) falls back to the cached catalog on disk.
	fresh := newAppWithStore(dir)
	gameDir := filepath.Join(t.TempDir(), "GTFO")
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatalf("mkdir gameDir: %v", err)
	}
	if err := os.WriteFile(filepath.Join(gameDir, "GTFO.exe"), []byte("exe"), 0o644); err != nil {
		t.Fatalf("write exe: %v", err)
	}
	if err := fresh.SetGameFolder("gtfo", gameDir); err != nil {
		t.Fatalf("SetGameFolder error: %v", err)
	}
	ok, err := fresh.VerifyGameFolder("gtfo")
	if err != nil {
		t.Fatalf("VerifyGameFolder error: %v", err)
	}
	if !ok {
		t.Fatalf("VerifyGameFolder = false, want true")
	}
}

func TestAppGetGameStateRunsFastReconcile(t *testing.T) {
	dir := t.TempDir()
	gameDir := filepath.Join(t.TempDir(), "GTFO")
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatalf("mkdir gameDir: %v", err)
	}

	a := newAppWithStore(dir)
	cfg, err := a.cfgStore.Load()
	if err != nil {
		t.Fatalf("load cfg: %v", err)
	}
	vaultVerDir := filepath.Join(a.cfgStore.VaultDir(cfg), "gtfo", "mod-a", "1.0.0")
	if err := os.MkdirAll(vaultVerDir, 0o755); err != nil {
		t.Fatalf("mkdir vault version dir: %v", err)
	}

	if err := a.stateStore.Save(&state.State{
		SchemaVersion: 1,
		Games: map[string]*state.GameState{
			"gtfo": {
				DeployedRoot: gameDir,
				Mods: map[string]*state.InstalledMod{
					"mod-a": {
						ID:      "mod-a",
						GameID:  "gtfo",
						Version: "1.0.0",
						Enabled: true,
						Status:  "ok",
						Files: []state.DeployedFile{
							{RelPath: "BepInEx/plugins/mod-a.dll", SHA256: "abc", Size: 10, Preserve: false},
						},
					},
				},
			},
		},
	}); err != nil {
		t.Fatalf("save state: %v", err)
	}

	gs, err := a.GetGameState("gtfo")
	if err != nil {
		t.Fatalf("GetGameState error: %v", err)
	}
	if gs.Mods["mod-a"] == nil || gs.Mods["mod-a"].Status != "drifted" {
		t.Fatalf("expected drifted status, got %+v", gs.Mods["mod-a"])
	}
}

func TestAppDetectAndMissingCatalogErrors(t *testing.T) {
	dir := t.TempDir()
	a := newAppWithStore(dir)

	if _, err := a.InstallMod("gtfo", "mod-a"); err == nil {
		t.Fatalf("expected error when no catalog is loaded")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeNotFound {
		t.Fatalf("expected ERR_NOT_FOUND, got %v", err)
	}

	// Verify DetectGameFolder uses currentCatalog and steamDet.
	steamRoot := filepath.Join(t.TempDir(), "Steam")
	gameDir := filepath.Join(steamRoot, "steamapps", "common", "GTFO")
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatalf("mkdir gameDir: %v", err)
	}
	if err := os.WriteFile(filepath.Join(gameDir, "GTFO.exe"), []byte("exe"), 0o644); err != nil {
		t.Fatalf("write exe: %v", err)
	}
	a.mu.Lock()
	a.currentCatalog = testCatalog()
	a.mu.Unlock()
	a.steamDet = steam.NewDetector(func() (string, error) { return steamRoot, nil })

	res, err := a.DetectGameFolder("gtfo")
	if err != nil {
		t.Fatalf("DetectGameFolder error: %v", err)
	}
	if !res.Verified || res.Path != gameDir {
		t.Fatalf("unexpected detect result: %+v (want %s)", res, gameDir)
	}

	if _, err := a.ChooseFolder("Select Game"); err == nil {
		t.Fatalf("expected ChooseFolder error before startup")
	}
	if a.CancelOperation("nonexistent") {
		t.Fatalf("CancelOperation(nonexistent) = true, want false")
	}
}

func TestAppApplyAppUpdateEmitsProgressAndQuits(t *testing.T) {
	payload := []byte("fake-rainstaller-binary-payload")
	sum := sha256.Sum256(payload)
	hexSum := hex.EncodeToString(sum[:])

	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/Rainstaller.exe":
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(payload)
		case "/Rainstaller.exe.sha256":
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write([]byte(hexSum + "  Rainstaller.exe\n"))
		case "/bad.sha256":
			w.WriteHeader(http.StatusInternalServerError)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	a := newAppWithStore(t.TempDir())
	events := captureEvents(a)

	var (
		launchedScript string
		quitCount      int
	)
	a.mu.Lock()
	a.quitFn = func() { quitCount++ }
	a.mu.Unlock()
	a.updater = updater.New(srv.Client(), srv.URL+"/releases/latest", config.AppVersion, config.UserAgent, func(scriptPath string) error {
		launchedScript = scriptPath
		return nil
	})
	t.Cleanup(func() {
		if launchedScript != "" {
			_ = os.RemoveAll(filepath.Dir(launchedScript))
		}
	})

	// Failure path must not call quitFn.
	if err := a.ApplyAppUpdate(srv.URL+"/Rainstaller.exe", srv.URL+"/bad.sha256"); err == nil {
		t.Fatalf("expected ApplyAppUpdate error on HTTP 500 sha256")
	}
	if quitCount != 0 {
		t.Fatalf("quitFn called %d times on error, want 0", quitCount)
	}

	if err := a.ApplyAppUpdate(srv.URL+"/Rainstaller.exe", srv.URL+"/Rainstaller.exe.sha256"); err != nil {
		t.Fatalf("ApplyAppUpdate error: %v", err)
	}
	if launchedScript == "" {
		t.Fatalf("expected swap script to be launched")
	}
	if quitCount != 1 {
		t.Fatalf("quitFn called %d times, want 1", quitCount)
	}

	sawDone := false
	for _, ev := range *events {
		if ev.name != "appupdate:progress" {
			continue
		}
		p, ok := ev.payload.(download.Progress)
		if !ok {
			t.Fatalf("appupdate:progress payload type = %T, want download.Progress", ev.payload)
		}
		if p.Percent == 100 {
			sawDone = true
		}
	}
	if !sawDone {
		t.Fatalf("expected appupdate:progress event with Percent=100, got %+v", *events)
	}
}

func TestAppStorageStatsClearOrphansAndRepairWithoutCatalog(t *testing.T) {
	dir := t.TempDir()
	a := newAppWithStore(dir)

	stats, err := a.GetStorageStats()
	if err != nil {
		t.Fatalf("GetStorageStats error: %v", err)
	}
	if stats.VaultRoot == "" {
		t.Fatalf("expected non-empty VaultRoot in %+v", stats)
	}

	reclaimed, err := a.ClearOrphanCache()
	if err != nil {
		t.Fatalf("ClearOrphanCache error: %v", err)
	}
	if reclaimed != 0 {
		t.Fatalf("reclaimed = %d, want 0", reclaimed)
	}

	if _, err := a.VerifyModIntegrity("gtfo", "missing"); err == nil {
		t.Fatalf("expected error for missing mod")
	}

	// RepairMod succeeds from an intact vault even when no catalog is loaded.
	gameDir := filepath.Join(t.TempDir(), "GTFO")
	pluginContent := []byte("hello-plugin")
	sum := sha256.Sum256(pluginContent)
	sumHex := hex.EncodeToString(sum[:])

	cfg, err := a.cfgStore.Load()
	if err != nil {
		t.Fatalf("load cfg: %v", err)
	}
	vaultPlugin := filepath.Join(a.cfgStore.VaultDir(cfg), "gtfo", "mod-a", "1.0.0", "BepInEx", "plugins", "mod-a.dll")
	if err := os.MkdirAll(filepath.Dir(vaultPlugin), 0o755); err != nil {
		t.Fatalf("mkdir vault plugin dir: %v", err)
	}
	if err := os.WriteFile(vaultPlugin, pluginContent, 0o644); err != nil {
		t.Fatalf("write vault plugin: %v", err)
	}
	if err := a.stateStore.Save(&state.State{
		SchemaVersion: 1,
		Games: map[string]*state.GameState{
			"gtfo": {
				DeployedRoot: gameDir,
				Mods: map[string]*state.InstalledMod{
					"mod-a": {
						ID:      "mod-a",
						GameID:  "gtfo",
						Version: "1.0.0",
						Enabled: true,
						Status:  "drifted",
						Files: []state.DeployedFile{
							{RelPath: "BepInEx/plugins/mod-a.dll", SHA256: sumHex, Size: int64(len(pluginContent)), Preserve: false},
						},
					},
				},
			},
		},
	}); err != nil {
		t.Fatalf("save state: %v", err)
	}
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatalf("mkdir gameDir: %v", err)
	}

	if err := a.RepairMod("gtfo", "mod-a"); err != nil {
		t.Fatalf("RepairMod error: %v", err)
	}
	got, err := os.ReadFile(filepath.Join(gameDir, "BepInEx", "plugins", "mod-a.dll"))
	if err != nil || string(got) != string(pluginContent) {
		t.Fatalf("repaired file = %q (err %v), want %q", got, err, pluginContent)
	}
}

func TestAppUpdateSettingsRejectsVaultRootAndGameFolders(t *testing.T) {
	a := newAppWithStore(t.TempDir())

	initial, err := a.GetSettings()
	if err != nil {
		t.Fatalf("GetSettings() error: %v", err)
	}

	vaultRoot := filepath.Join(t.TempDir(), "custom-vault")
	if _, err := a.UpdateSettings(config.ConfigPatch{VaultRoot: &vaultRoot}); err == nil {
		t.Fatalf("expected ERR_VALIDATION when patching VaultRoot")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected code %q, got %v", errs.CodeValidation, err)
	}

	emptyRoot := ""
	if _, err := a.UpdateSettings(config.ConfigPatch{VaultRoot: &emptyRoot}); err == nil {
		t.Fatalf("expected ERR_VALIDATION when patching non-nil empty VaultRoot")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected code %q, got %v", errs.CodeValidation, err)
	}

	if _, err := a.UpdateSettings(config.ConfigPatch{GameFolders: map[string]string{"gtfo": filepath.Join(t.TempDir(), "GTFO")}}); err == nil {
		t.Fatalf("expected ERR_VALIDATION when patching GameFolders")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected code %q, got %v", errs.CodeValidation, err)
	}

	after, err := a.GetSettings()
	if err != nil {
		t.Fatalf("GetSettings() after rejected patches error: %v", err)
	}
	if after.VaultRoot != initial.VaultRoot || len(after.GameFolders) != len(initial.GameFolders) {
		t.Fatalf("config mutated by rejected patches: before=%+v after=%+v", initial, after)
	}
}

func TestAppFetchCatalogClearsCurrentCatalogWhenSourceNone(t *testing.T) {
	dir := t.TempDir()
	cat := testCatalog()
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/catalog.json" {
			w.Header().Set("Content-Type", "application/json")
			_ = json.NewEncoder(w).Encode(cat)
			return
		}
		w.WriteHeader(http.StatusNotFound)
	}))
	defer srv.Close()

	a := newAppWithStore(dir)
	a.catClient = catalog.NewClient(srv.Client(), a.cfgStore.CatalogCachePath(), config.UserAgent)
	events := captureEvents(a)

	goodURL := srv.URL + "/catalog.json"
	if _, err := a.UpdateSettings(config.ConfigPatch{CatalogURL: &goodURL}); err != nil {
		t.Fatalf("UpdateSettings(goodURL) error: %v", err)
	}
	res1, err := a.FetchCatalog(false)
	if err != nil || res1.Source != "remote" || res1.Catalog == nil {
		t.Fatalf("first FetchCatalog = (%+v, %v), want remote catalog", res1, err)
	}
	a.mu.RLock()
	loadedBefore := a.currentCatalog
	a.mu.RUnlock()
	if loadedBefore == nil {
		t.Fatalf("expected currentCatalog populated after remote fetch")
	}

	missingURL := srv.URL + "/missing.json"
	if _, err := a.UpdateSettings(config.ConfigPatch{CatalogURL: &missingURL}); err != nil {
		t.Fatalf("UpdateSettings(missingURL) error: %v", err)
	}
	res2, err := a.FetchCatalog(true)
	if err != nil {
		t.Fatalf("second FetchCatalog error: %v", err)
	}
	if res2.Source != "none" || res2.Catalog != nil {
		t.Fatalf("second FetchCatalog = %+v, want source=none and nil catalog", res2)
	}

	a.mu.RLock()
	loadedAfter := a.currentCatalog
	a.mu.RUnlock()
	if loadedAfter != nil {
		t.Fatalf("expected currentCatalog to be cleared on source=none, got %+v", loadedAfter)
	}

	sawNone := false
	for _, ev := range *events {
		if ev.name == "catalog:source" && ev.payload == "none" {
			sawNone = true
			break
		}
	}
	if !sawNone {
		t.Fatalf("expected catalog:source event with payload \"none\", got %+v", *events)
	}
}
