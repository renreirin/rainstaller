package main

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/deploy"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/platform"
	"github.com/renreirin/Rainstaller/internal/state"
	"github.com/renreirin/Rainstaller/internal/steam"
	"github.com/renreirin/Rainstaller/internal/updater"
	wailsruntime "github.com/wailsapp/wails/v2/pkg/runtime"
)

// App is the thin Wails-bound facade delegating operations to internal packages.
type App struct {
	mu             sync.RWMutex
	ctx            context.Context
	currentCatalog *catalog.Catalog
	emitFn         func(name string, payload any)
	quitFn         func()

	cfgStore   *config.Store
	stateStore *state.Store
	catClient  *catalog.Client
	steamDet   *steam.Detector
	dl         *download.Downloader
	engine     *deploy.Engine
	updater    *updater.Updater
}

// NewApp initializes App backed by the OS user configuration directory.
func NewApp() (*App, error) {
	cfgStore, err := config.DefaultStore()
	if err != nil {
		return nil, err
	}
	return newApp(cfgStore), nil
}

func newAppWithStore(baseDir string) *App {
	return newApp(config.NewStore(baseDir))
}

func newApp(cfgStore *config.Store) *App {
	stateStore := state.NewStore(cfgStore.StatePath())
	catClient := catalog.NewClient(nil, cfgStore.CatalogCachePath(), config.UserAgent)
	steamDet := steam.DefaultDetector()
	dl := download.New(nil, config.UserAgent)
	upd := updater.New(nil, updater.ReleaseAPIURL, config.AppVersion, config.UserAgent, nil)

	a := &App{
		cfgStore:   cfgStore,
		stateStore: stateStore,
		catClient:  catClient,
		steamDet:   steamDet,
		dl:         dl,
		updater:    upd,
	}
	a.engine = deploy.NewEngine(cfgStore, stateStore, dl, steamDet, a.emit)
	return a
}

func (a *App) startup(ctx context.Context) {
	a.mu.Lock()
	a.ctx = ctx
	a.emitFn = func(name string, payload any) {
		wailsruntime.EventsEmit(ctx, name, payload)
	}
	a.quitFn = func() {
		wailsruntime.Quit(ctx)
	}
	a.mu.Unlock()
}

func (a *App) context() context.Context {
	a.mu.RLock()
	ctx := a.ctx
	a.mu.RUnlock()
	if ctx != nil {
		return ctx
	}
	return context.Background()
}

func (a *App) emit(name string, payload any) {
	a.mu.RLock()
	fn := a.emitFn
	a.mu.RUnlock()
	if fn != nil {
		fn(name, payload)
	}
}

func (a *App) getCatalog() (*catalog.Catalog, error) {
	a.mu.RLock()
	cat := a.currentCatalog
	a.mu.RUnlock()
	if cat != nil {
		return cat, nil
	}
	cached, _, err := a.catClient.LoadCache()
	if err != nil {
		return nil, err
	}
	if cached == nil {
		return nil, errs.New(errs.CodeNotFound, "Catalog is not loaded")
	}
	a.mu.Lock()
	if a.currentCatalog == nil {
		a.currentCatalog = cached
	} else {
		cached = a.currentCatalog
	}
	a.mu.Unlock()
	return cached, nil
}

func (a *App) findGame(gameID string) (*catalog.Game, error) {
	cat, err := a.getCatalog()
	if err != nil {
		return nil, err
	}
	for i := range cat.Games {
		if cat.Games[i].ID == gameID {
			return &cat.Games[i], nil
		}
	}
	return nil, errs.New(
		errs.CodeNotFound,
		fmt.Sprintf("Game %q not found in catalog", gameID),
		map[string]any{"gameId": gameID},
	)
}

// FetchCatalog fetches the configured HTTPS catalog, updates currentCatalog, and emits catalog:source.
func (a *App) FetchCatalog(force bool) (catalog.FetchResult, error) {
	cfg, err := a.cfgStore.Load()
	if err != nil {
		return catalog.FetchResult{}, err
	}
	res, err := a.catClient.Fetch(a.context(), cfg.CatalogURL, force)
	if err != nil {
		return catalog.FetchResult{}, err
	}
	a.mu.Lock()
	a.currentCatalog = res.Catalog
	a.mu.Unlock()
	a.emit("catalog:source", res.Source)
	return res, nil
}

// GetCatalogMeta returns metadata for the active or cached catalog.
func (a *App) GetCatalogMeta() (catalog.CatalogMeta, error) {
	return a.catClient.Meta()
}

// DetectGameFolder locates gameID across Steam libraries using catalog detection metadata.
func (a *App) DetectGameFolder(gameID string) (steam.DetectResult, error) {
	game, err := a.findGame(gameID)
	if err != nil {
		return steam.DetectResult{Source: "none"}, err
	}
	return a.steamDet.DetectGame(game.Detect)
}

// SetGameFolder updates the configured game folder override.
func (a *App) SetGameFolder(gameID, path string) error {
	return a.engine.SetGameFolder(gameID, path)
}

// ResetGameFolder clears the custom game folder override when no mods are enabled.
func (a *App) ResetGameFolder(gameID string) error {
	return a.engine.ResetGameFolder(gameID)
}

// ChooseFolder opens the native OS directory picker dialog.
func (a *App) ChooseFolder(title string) (string, error) {
	a.mu.RLock()
	ctx := a.ctx
	a.mu.RUnlock()
	if ctx == nil {
		return "", errs.New(errs.CodeValidation, "Application window is not initialized")
	}
	return wailsruntime.OpenDirectoryDialog(ctx, wailsruntime.OpenDialogOptions{
		Title: title,
	})
}

// OpenFolder opens an existing directory in the OS file manager.
func (a *App) OpenFolder(path string) error {
	return platform.OpenFolder(path)
}

// VerifyGameFolder checks whether the configured or deployed game folder contains its expected executable.
func (a *App) VerifyGameFolder(gameID string) (bool, error) {
	game, err := a.findGame(gameID)
	if err != nil {
		return false, err
	}
	cfg, err := a.cfgStore.Load()
	if err != nil {
		return false, err
	}
	folder := strings.TrimSpace(cfg.GameFolders[gameID])
	if folder == "" {
		st, err := a.stateStore.Load()
		if err != nil {
			return false, err
		}
		if gs := st.Games[gameID]; gs != nil {
			folder = strings.TrimSpace(gs.DeployedRoot)
		}
	}
	if folder == "" {
		return false, nil
	}
	return a.steamDet.VerifyFolder(folder, game.Detect.Executable), nil
}

// GetGameState runs fast reconciliation and returns the persisted state for gameID.
func (a *App) GetGameState(gameID string) (*state.GameState, error) {
	return a.engine.ReconcileGame(gameID)
}

// InstallMod downloads, stages, and deploys modID (and required dependencies) for gameID.
func (a *App) InstallMod(gameID, modID string) (deploy.InstallResult, error) {
	cat, err := a.getCatalog()
	if err != nil {
		return deploy.InstallResult{}, err
	}
	return a.engine.InstallMod(a.context(), cat, gameID, modID)
}

// CancelOperation requests cancellation of an active download for modID.
func (a *App) CancelOperation(modID string) bool {
	return a.engine.CancelOperation(modID)
}

// EnableMod re-deploys modID from the vault, optionally enabling disabled dependencies.
func (a *App) EnableMod(gameID, modID string, cascade bool) ([]string, error) {
	return a.engine.EnableMod(a.context(), gameID, modID, cascade)
}

// DisableMod undeploys modID, optionally cascading to enabled dependents.
func (a *App) DisableMod(gameID, modID string, cascade bool) ([]string, error) {
	return a.engine.DisableMod(a.context(), gameID, modID, cascade)
}

// UpdateMod updates modID to the catalog version while preserving user-modified configs.
func (a *App) UpdateMod(gameID, modID string) error {
	cat, err := a.getCatalog()
	if err != nil {
		return err
	}
	return a.engine.UpdateMod(a.context(), cat, gameID, modID)
}

// UpdateAll updates all outdated installed mods for gameID in topological order.
func (a *App) UpdateAll(gameID string) (deploy.UpdateAllResult, error) {
	cat, err := a.getCatalog()
	if err != nil {
		return deploy.UpdateAllResult{}, err
	}
	return a.engine.UpdateAll(a.context(), cat, gameID)
}

// UninstallMod disables (if enabled) and removes modID from disk and state.
func (a *App) UninstallMod(gameID, modID string, cascade, removeModifiedConfigs bool) ([]string, error) {
	return a.engine.UninstallMod(a.context(), gameID, modID, cascade, removeModifiedConfigs)
}

// VerifyModIntegrity runs deep SHA-256 verification on vault and deployed files for modID.
func (a *App) VerifyModIntegrity(gameID, modID string) (deploy.VerifyResult, error) {
	return a.engine.VerifyModIntegrity(gameID, modID)
}

// RepairMod restores missing or corrupted files from the vault, re-downloading if a catalog is available.
func (a *App) RepairMod(gameID, modID string) error {
	cat, _ := a.getCatalog()
	return a.engine.RepairMod(a.context(), cat, gameID, modID)
}

// GetSettings returns the current persisted configuration.
func (a *App) GetSettings() (config.Config, error) {
	return a.cfgStore.Load()
}

// UpdateSettings applies a partial configuration patch and saves atomically.
// VaultRoot and GameFolders must be changed through SetVaultRoot, SetGameFolder, or ResetGameFolder.
func (a *App) UpdateSettings(patch config.ConfigPatch) (config.Config, error) {
	if patch.VaultRoot != nil {
		return config.Config{}, errs.New(
			errs.CodeValidation,
			"Use SetVaultRoot to change the vault root",
		)
	}
	if len(patch.GameFolders) > 0 {
		return config.Config{}, errs.New(
			errs.CodeValidation,
			"Use SetGameFolder or ResetGameFolder to change game folders",
		)
	}
	return a.cfgStore.Update(patch)
}

// SetVaultRoot migrates vault/ and backups/ to path.
func (a *App) SetVaultRoot(path string) error {
	return a.engine.SetVaultRoot(a.context(), path)
}

// GetStorageStats returns disk usage across vault, backups, and reclaimable orphans.
func (a *App) GetStorageStats() (deploy.StorageStats, error) {
	return a.engine.GetStorageStats()
}

// ClearOrphanCache removes unreferenced vault and backup files and returns reclaimed bytes.
func (a *App) ClearOrphanCache() (int64, error) {
	return a.engine.ClearOrphanCache()
}

// GetAppVersion returns the running Rainstaller version.
func (a *App) GetAppVersion() string {
	return config.AppVersion
}

// CheckForUpdate checks GitHub Releases for a newer stable Rainstaller build.
func (a *App) CheckForUpdate() (updater.UpdateInfo, error) {
	return a.updater.Check(a.context())
}

// ApplyAppUpdate downloads and verifies the release executable, launches the swap script, and quits.
func (a *App) ApplyAppUpdate(exeURL, sha256URL string) error {
	exePath, err := os.Executable()
	if err != nil {
		return fmt.Errorf("resolve current executable: %w", err)
	}
	absExe, err := filepath.Abs(exePath)
	if err != nil {
		return fmt.Errorf("resolve absolute executable path: %w", err)
	}
	if _, err := a.updater.Apply(a.context(), exeURL, sha256URL, absExe, func(p download.Progress) {
		a.emit("appupdate:progress", p)
	}); err != nil {
		return err
	}
	a.mu.RLock()
	quit := a.quitFn
	a.mu.RUnlock()
	if quit != nil {
		quit()
	}
	return nil
}
