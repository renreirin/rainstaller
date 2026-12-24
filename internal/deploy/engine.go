package deploy

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
	"github.com/renreirin/Rainstaller/internal/steam"
	"github.com/renreirin/Rainstaller/internal/vault"
)

// OpProgress describes a stage update emitted on the mod:op event channel.
type OpProgress struct {
	GameID  string  `json:"gameId"`
	ModID   string  `json:"modId"`
	Stage   string  `json:"stage"`
	Percent float64 `json:"percent"`
	Message string  `json:"message"`
}

// InstallResult reports the topological mod IDs installed/enabled and any user-facing notices.
type InstallResult struct {
	Installed []string `json:"installed"`
	Notices   []string `json:"notices,omitempty"`
}

type fileSpec struct {
	RelPath  string
	SHA256   string
	Size     int64
	Preserve bool
}

type plannedMod struct {
	id         string
	name       string
	version    string
	role       string
	requires   []string
	files      []fileSpec
	prevFiles  map[string]state.DeployedFile
	isReenable bool
	existing   *state.InstalledMod
}

// deployTxn records reversible file operations and temporary cleanup across a multi-mod deploy.
type deployTxn struct {
	rollbacks []func()
	tempFiles []string
}

func (tx *deployTxn) rollback() {
	for i := len(tx.rollbacks) - 1; i >= 0; i-- {
		tx.rollbacks[i]()
	}
	tx.cleanupTemps()
}

func (tx *deployTxn) cleanupTemps() {
	for _, p := range tx.tempFiles {
		_ = os.Remove(p)
	}
	tx.tempFiles = nil
}

// Engine serializes Managed Toggle operations per game using copy-deploy from an immutable vault.
type Engine struct {
	cfgStore   *config.Store
	stateStore *state.Store
	dl         *download.Downloader
	steamDet   *steam.Detector
	onEvent    func(name string, payload any)

	mu        sync.Mutex
	gameLocks map[string]*sync.Mutex
	opMu      sync.RWMutex
}

// NewEngine constructs a Managed Toggle Engine.
func NewEngine(
	cfgStore *config.Store,
	stateStore *state.Store,
	dl *download.Downloader,
	steamDet *steam.Detector,
	onEvent func(name string, payload any),
) *Engine {
	return &Engine{
		cfgStore:   cfgStore,
		stateStore: stateStore,
		dl:         dl,
		steamDet:   steamDet,
		onEvent:    onEvent,
		gameLocks:  make(map[string]*sync.Mutex),
	}
}

// CancelOperation requests cancellation of an active download for modID.
func (e *Engine) CancelOperation(modID string) bool {
	if e.dl == nil {
		return false
	}
	return e.dl.Cancel(modID)
}

// InstallMod resolves transitive dependencies in topological order, downloads and stages
// missing payloads into the vault, checks case-insensitive collisions across the full plan,
// and copy-deploys transactionally with rollback on any mid-copy failure.
func (e *Engine) InstallMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) (InstallResult, error) {
	if cat == nil {
		return InstallResult{}, errs.New(errs.CodeValidation, "Catalog is empty")
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return InstallResult{}, err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return InstallResult{}, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return InstallResult{}, err
	}
	gs := st.EnsureGame(gameID)

	game, err := findCatalogGame(cat, gameID)
	if err != nil {
		return InstallResult{}, err
	}
	gameDir, err := e.resolveGameDir(cfg, gs, game)
	if err != nil {
		return InstallResult{}, err
	}
	if gs.DeployedRoot != "" && hasEnabledMods(gs) && !samePath(gs.DeployedRoot, gameDir) {
		return InstallResult{}, errs.New(
			errs.CodeEnabledModsExist,
			fmt.Sprintf("Enabled mods are already deployed to %q; disable them before switching to %q", gs.DeployedRoot, gameDir),
			map[string]any{"gameId": gameID, "deployedRoot": gs.DeployedRoot, "targetRoot": gameDir},
		)
	}

	e.emitOp(gameID, modID, "resolving", 0, "Resolving dependencies")
	topoMods, err := buildInstallPlan(cat, gameID, modID)
	if err != nil {
		e.emitOp(gameID, modID, "error", 0, err.Error())
		return InstallResult{}, err
	}

	v := e.vaultFor(cfg)
	backupsGameDir := e.backupsDir(cfg, gameID)

	// Stage all missing payloads into the immutable vault before touching the game directory.
	if err := os.MkdirAll(v.Root(), 0o755); err != nil {
		return InstallResult{}, fmt.Errorf("deploy: create vault root: %w", err)
	}
	tmpDir, err := os.MkdirTemp(v.Root(), ".dl-*")
	if err != nil {
		return InstallResult{}, fmt.Errorf("deploy: create download temp dir: %w", err)
	}
	defer os.RemoveAll(tmpDir)

	var (
		plan         []plannedMod
		newlyStaged  []string
		ignoreModIDs = make(map[string]bool)
	)
	cleanupStaged := func() {
		for _, dir := range newlyStaged {
			_ = os.RemoveAll(dir)
		}
	}

	for _, cm := range topoMods {
		existing := gs.Mods[cm.ID]
		if existing != nil && existing.Enabled {
			continue
		}

		// Reuse existing vault payload when a dependency or target is already installed but disabled.
		if existing != nil && vaultDirExists(v.ModVersionDir(gameID, cm.ID, existing.Version)) {
			specs := make([]fileSpec, len(existing.Files))
			prev := make(map[string]state.DeployedFile, len(existing.Files))
			for i, f := range existing.Files {
				specs[i] = fileSpec{RelPath: f.RelPath, SHA256: f.SHA256, Size: f.Size, Preserve: f.Preserve}
				prev[state.NormalizePathKey(f.RelPath)] = f
			}
			ignoreModIDs[cm.ID] = true
			plan = append(plan, plannedMod{
				id:         cm.ID,
				name:       existing.Name,
				version:    existing.Version,
				role:       existing.Role,
				requires:   append([]string(nil), existing.Requires...),
				files:      specs,
				prevFiles:  prev,
				isReenable: true,
				existing:   existing,
			})
			continue
		}

		versionDir := v.ModVersionDir(gameID, cm.ID, cm.Version)
		hadVersion := vaultDirExists(versionDir)
		staged, err := e.stageModVersion(ctx, gameID, v, cm, tmpDir)
		if err != nil {
			cleanupStaged()
			e.emitOp(gameID, cm.ID, "error", 0, err.Error())
			return InstallResult{}, err
		}
		if !hadVersion {
			newlyStaged = append(newlyStaged, versionDir)
		}

		specs := make([]fileSpec, len(staged))
		for i, sf := range staged {
			specs[i] = fileSpec{RelPath: sf.RelPath, SHA256: sf.SHA256, Size: sf.Size, Preserve: sf.Preserve}
		}
		plan = append(plan, plannedMod{
			id:       cm.ID,
			name:     cm.Name,
			version:  cm.Version,
			role:     cm.Role,
			requires: append([]string(nil), cm.Requires...),
			files:    specs,
			existing: existing,
		})
	}

	if len(plan) == 0 {
		e.emitOp(gameID, modID, "done", 100, "Already installed")
		return InstallResult{Installed: []string{}}, nil
	}

	if err := checkCollisions(gs, plan, ignoreModIDs); err != nil {
		cleanupStaged()
		e.emitOp(gameID, modID, "error", 0, err.Error())
		return InstallResult{}, err
	}

	// Detect pre-existing unmanaged BepInEx/ before deploying any framework mod.
	var notices []string
	for _, pm := range plan {
		if strings.EqualFold(pm.role, "framework") && detectUnmanagedBepInEx(gameDir, gs) {
			label := pm.name
			if label == "" {
				label = pm.id
			}
			notices = append(notices, fmt.Sprintf(
				"Detected pre-existing unmanaged BepInEx/ directory in %s. Existing conflicting files are backed up before %s is deployed.",
				gameDir, label,
			))
			break
		}
	}

	tx := &deployTxn{}
	pendingBackups := make(map[string]state.BackupEntry)
	now := nowRFC3339()
	installedIDs := make([]string, 0, len(plan))
	deployedMods := make([]*state.InstalledMod, 0, len(plan))

	for i, pm := range plan {
		pct := float64(i) * 100 / float64(len(plan))
		e.emitOp(gameID, pm.id, "deploying", pct, fmt.Sprintf("Deploying %s", pm.id))

		versionDir := v.ModVersionDir(gameID, pm.id, pm.version)
		deployedFiles, err := deployModFiles(tx, gameDir, backupsGameDir, versionDir, pm.files, pm.prevFiles, gs.Backups, pendingBackups, pm.isReenable, false)
		if err != nil {
			tx.rollback()
			cleanupStaged()
			e.emitOp(gameID, pm.id, "error", pct, err.Error())
			return InstallResult{}, err
		}

		installedAt := now
		if pm.existing != nil && pm.existing.InstalledAt != "" {
			installedAt = pm.existing.InstalledAt
		}
		deployedMods = append(deployedMods, &state.InstalledMod{
			ID:          pm.id,
			GameID:      gameID,
			Name:        pm.name,
			Version:     pm.version,
			Role:        pm.role,
			Enabled:     true,
			Status:      "ok",
			Requires:    pm.requires,
			InstalledAt: installedAt,
			UpdatedAt:   now,
			Files:       deployedFiles,
		})
		installedIDs = append(installedIDs, pm.id)
	}

	if err := e.stateStore.Update(func(cur *state.State) error {
		curGS := cur.EnsureGame(gameID)
		curGS.DeployedRoot = gameDir
		for k, entry := range pendingBackups {
			curGS.Backups[k] = entry
		}
		for _, m := range deployedMods {
			curGS.Mods[m.ID] = m
		}
		return nil
	}); err != nil {
		tx.rollback()
		cleanupStaged()
		return InstallResult{}, err
	}
	tx.cleanupTemps()

	e.emit("state:changed", map[string]any{"gameId": gameID})
	e.emitOp(gameID, modID, "done", 100, "Install complete")
	return InstallResult{Installed: installedIDs, Notices: notices}, nil
}

// EnableMod re-deploys an installed disabled mod directly from the immutable vault.
// If required dependencies are disabled and enableDeps is false, returns ERR_MISSING_DEPS.
func (e *Engine) EnableMod(ctx context.Context, gameID, modID string, enableDeps bool) ([]string, error) {
	if err := ctx.Err(); err != nil {
		return nil, errs.New(errs.CodeCancelled, fmt.Sprintf("Enable cancelled for %q", modID), map[string]any{"modId": modID})
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return nil, err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return nil, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return nil, err
	}
	gs := st.EnsureGame(gameID)

	target := gs.Mods[modID]
	if target == nil {
		return nil, errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}
	if target.Enabled {
		return []string{}, nil
	}

	gameDir, err := e.resolveDeployedGameDir(cfg, gs, gameID)
	if err != nil {
		return nil, err
	}

	order, disabledDeps, notInstalled := findTransitiveDepsForEnable(gs, modID)
	if len(notInstalled) > 0 || (len(disabledDeps) > 0 && !enableDeps) {
		blocking := append(append([]string(nil), notInstalled...), disabledDeps...)
		return nil, errs.New(
			errs.CodeMissingDeps,
			fmt.Sprintf("Mod %q requires dependencies to be enabled first: %s", modID, strings.Join(blocking, ", ")),
			map[string]any{
				"modId":        modID,
				"missingDeps":  blocking,
				"disabledDeps": disabledDeps,
				"notInstalled": notInstalled,
			},
		)
	}

	v := e.vaultFor(cfg)
	backupsGameDir := e.backupsDir(cfg, gameID)

	var (
		plan         []plannedMod
		ignoreModIDs = make(map[string]bool)
	)
	for _, id := range order {
		m := gs.Mods[id]
		versionDir := v.ModVersionDir(gameID, m.ID, m.Version)
		if !vaultDirExists(versionDir) {
			return nil, errs.New(
				errs.CodeNotFound,
				fmt.Sprintf("Vault payload missing for %q (%s)", m.ID, m.Version),
				map[string]any{"gameId": gameID, "modId": m.ID, "version": m.Version},
			)
		}
		specs := make([]fileSpec, len(m.Files))
		prev := make(map[string]state.DeployedFile, len(m.Files))
		for i, f := range m.Files {
			specs[i] = fileSpec{RelPath: f.RelPath, SHA256: f.SHA256, Size: f.Size, Preserve: f.Preserve}
			prev[state.NormalizePathKey(f.RelPath)] = f
		}
		ignoreModIDs[m.ID] = true
		plan = append(plan, plannedMod{
			id:         m.ID,
			name:       m.Name,
			version:    m.Version,
			role:       m.Role,
			requires:   append([]string(nil), m.Requires...),
			files:      specs,
			prevFiles:  prev,
			isReenable: true,
			existing:   m,
		})
	}

	if err := checkCollisions(gs, plan, ignoreModIDs); err != nil {
		e.emitOp(gameID, modID, "error", 0, err.Error())
		return nil, err
	}

	tx := &deployTxn{}
	pendingBackups := make(map[string]state.BackupEntry)
	now := nowRFC3339()
	enabledIDs := make([]string, 0, len(plan))
	updatedFiles := make(map[string][]state.DeployedFile, len(plan))

	for i, pm := range plan {
		pct := float64(i) * 100 / float64(len(plan))
		e.emitOp(gameID, pm.id, "enabling", pct, fmt.Sprintf("Enabling %s", pm.id))

		versionDir := v.ModVersionDir(gameID, pm.id, pm.version)
		deployedFiles, err := deployModFiles(tx, gameDir, backupsGameDir, versionDir, pm.files, pm.prevFiles, gs.Backups, pendingBackups, true, false)
		if err != nil {
			tx.rollback()
			e.emitOp(gameID, pm.id, "error", pct, err.Error())
			return nil, err
		}
		updatedFiles[pm.id] = deployedFiles
		enabledIDs = append(enabledIDs, pm.id)
	}

	if err := e.stateStore.Update(func(cur *state.State) error {
		curGS := cur.EnsureGame(gameID)
		curGS.DeployedRoot = gameDir
		for k, entry := range pendingBackups {
			curGS.Backups[k] = entry
		}
		for _, id := range enabledIDs {
			m := curGS.Mods[id]
			if m == nil {
				return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", id, gameID), map[string]any{"gameId": gameID, "modId": id})
			}
			m.Files = updatedFiles[id]
			m.Enabled = true
			m.Status = "ok"
			m.UpdatedAt = now
		}
		return nil
	}); err != nil {
		tx.rollback()
		return nil, err
	}
	tx.cleanupTemps()

	e.emit("state:changed", map[string]any{"gameId": gameID})
	e.emitOp(gameID, modID, "done", 100, "Enable complete")
	return enabledIDs, nil
}

// DisableMod removes a mod's deployed files (preserving user-edited preserved configs),
// prunes empty directories up to the game root, and restores unshared backups.
// If transitive enabled dependents exist and cascade is false, returns ERR_DEPENDENTS.
func (e *Engine) DisableMod(ctx context.Context, gameID, modID string, cascade bool) ([]string, error) {
	if err := ctx.Err(); err != nil {
		return nil, errs.New(errs.CodeCancelled, fmt.Sprintf("Disable cancelled for %q", modID), map[string]any{"modId": modID})
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return nil, err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return nil, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return nil, err
	}
	gs := st.EnsureGame(gameID)

	target := gs.Mods[modID]
	if target == nil {
		return nil, errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}
	if !target.Enabled {
		return []string{}, nil
	}

	dependents := findEnabledDependents(gs, modID)
	if len(dependents) > 0 && !cascade {
		return nil, errs.New(
			errs.CodeDependents,
			fmt.Sprintf("Cannot disable %q because enabled mods depend on it: %s", modID, strings.Join(dependents, ", ")),
			map[string]any{
				"modId":      modID,
				"dependents": dependents,
			},
		)
	}

	gameDir, err := e.resolveDeployedGameDir(cfg, gs, gameID)
	if err != nil {
		return nil, err
	}
	backupsGameDir := e.backupsDir(cfg, gameID)

	order := append(append([]string(nil), dependents...), modID)
	disabled := make([]string, 0, len(order))
	now := nowRFC3339()

	for i, id := range order {
		m := gs.Mods[id]
		if m == nil || !m.Enabled {
			continue
		}
		pct := float64(i) * 100 / float64(len(order))
		e.emitOp(gameID, id, "disabling", pct, fmt.Sprintf("Disabling %s", id))

		outcome, err := undeployModFiles(gameDir, backupsGameDir, m, gs, nil, false)
		if err != nil {
			e.emitOp(gameID, id, "error", pct, err.Error())
			return disabled, err
		}

		if err := e.stateStore.Update(func(cur *state.State) error {
			curGS := cur.EnsureGame(gameID)
			curMod := curGS.Mods[id]
			if curMod == nil {
				return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", id, gameID), map[string]any{"gameId": gameID, "modId": id})
			}
			curMod.Files = outcome.updatedFiles
			curMod.Enabled = false
			curMod.Status = "ok"
			curMod.UpdatedAt = now
			for _, key := range outcome.deletedBackupKeys {
				delete(curGS.Backups, key)
			}
			return nil
		}); err != nil {
			return disabled, err
		}

		// Delete backup blobs only after state.json has committed so retries never lose originals.
		for _, bakPath := range outcome.deletedBackupPaths {
			_ = os.Remove(bakPath)
		}

		m.Files = outcome.updatedFiles
		m.Enabled = false
		m.Status = "ok"
		m.UpdatedAt = now
		for _, key := range outcome.deletedBackupKeys {
			delete(gs.Backups, key)
		}

		e.emit("state:changed", map[string]any{"gameId": gameID})
		disabled = append(disabled, id)
	}

	e.emitOp(gameID, modID, "done", 100, "Disable complete")
	return disabled, nil
}

func (e *Engine) tryAcquireOp() (func(), error) {
	if !e.opMu.TryRLock() {
		return nil, errs.New(errs.CodeBusy, "Cannot run mod operation while storage maintenance is running")
	}
	return e.opMu.RUnlock, nil
}

func (e *Engine) tryAcquireExclusive(action string) (func(), error) {
	if !e.opMu.TryLock() {
		return nil, errs.New(errs.CodeBusy, fmt.Sprintf("Cannot %s while another operation is running", action))
	}
	if e.dl != nil && e.dl.HasActive() {
		e.opMu.Unlock()
		return nil, errs.New(errs.CodeBusy, fmt.Sprintf("Cannot %s while a download is active", action))
	}
	return e.opMu.Unlock, nil
}

func (e *Engine) lockGame(gameID string) func() {
	e.mu.Lock()
	gm, ok := e.gameLocks[gameID]
	if !ok {
		gm = &sync.Mutex{}
		e.gameLocks[gameID] = gm
	}
	e.mu.Unlock()

	gm.Lock()
	return gm.Unlock
}

func (e *Engine) vaultFor(cfg config.Config) *vault.Vault {
	return vault.New(e.cfgStore.VaultDir(cfg), vault.ExtractLimits{})
}

func (e *Engine) backupsDir(cfg config.Config, gameID string) string {
	return filepath.Join(e.cfgStore.BackupsDir(cfg), gameID)
}

func (e *Engine) emit(name string, payload any) {
	if e.onEvent != nil {
		e.onEvent(name, payload)
	}
}

func (e *Engine) emitOp(gameID, modID, stage string, percent float64, message string) {
	e.emit("mod:op", OpProgress{
		GameID:  gameID,
		ModID:   modID,
		Stage:   stage,
		Percent: percent,
		Message: message,
	})
}

func (e *Engine) stageModVersion(
	ctx context.Context,
	gameID string,
	v *vault.Vault,
	mod catalog.Mod,
	tmpDir string,
) ([]vault.StagedFile, error) {
	if e.dl == nil {
		return nil, errors.New("deploy: downloader is not configured")
	}

	e.emitOp(gameID, mod.ID, "downloading", 0, fmt.Sprintf("Downloading %s", mod.ID))
	ext := ".bin"
	if mod.Install.Type == "archive" {
		ext = ".zip"
	} else if modExt := filepath.Ext(mod.Download.Filename); isSafeDownloadExt(modExt) {
		ext = modExt
	}
	tmpFile, err := os.CreateTemp(tmpDir, "dl-*"+ext)
	if err != nil {
		return nil, err
	}
	dlPath := tmpFile.Name()
	if err := tmpFile.Close(); err != nil {
		_ = os.Remove(dlPath)
		return nil, err
	}
	defer os.Remove(dlPath)

	_, _, err = e.dl.Download(ctx, mod.ID, mod.Download.URL, dlPath, mod.Download.SHA256, func(p download.Progress) {
		e.emit("download:progress", p)
	})
	if err != nil {
		return nil, err
	}

	e.emitOp(gameID, mod.ID, "staging", 0, fmt.Sprintf("Staging %s", mod.ID))
	switch mod.Install.Type {
	case "file":
		return v.StageFile(gameID, mod.ID, mod.Version, dlPath, mod.Install, mod.Download.Filename)
	case "archive":
		return v.StageArchive(gameID, mod.ID, mod.Version, dlPath, mod.Install)
	default:
		return nil, errs.New(
			errs.CodeValidation,
			fmt.Sprintf("Mod %q uses unsupported install strategy %q", mod.ID, mod.Install.Type),
			map[string]any{"modId": mod.ID, "installType": mod.Install.Type},
		)
	}
}

func (e *Engine) resolveGameDir(cfg config.Config, gs *state.GameState, game *catalog.Game) (string, error) {
	gameDir := strings.TrimSpace(cfg.GameFolders[game.ID])
	if gameDir == "" && e.steamDet != nil {
		res, err := e.steamDet.DetectGame(game.Detect)
		if err == nil && strings.TrimSpace(res.Path) != "" {
			gameDir = res.Path
		}
	}
	if gameDir == "" && strings.TrimSpace(gs.DeployedRoot) != "" {
		gameDir = strings.TrimSpace(gs.DeployedRoot)
	}
	gameDir = cleanOSPath(gameDir)
	if gameDir == "" || !verifyGameExecutable(e.steamDet, gameDir, game.Detect.Executable) {
		return "", errs.New(
			errs.CodeGameExeMissing,
			fmt.Sprintf("Game executable %q not found in %q", game.Detect.Executable, gameDir),
			map[string]any{"gameId": game.ID, "path": gameDir, "executable": game.Detect.Executable},
		)
	}
	return gameDir, nil
}

func (e *Engine) resolveDeployedGameDir(cfg config.Config, gs *state.GameState, gameID string) (string, error) {
	gameDir := strings.TrimSpace(gs.DeployedRoot)
	if gameDir == "" {
		gameDir = strings.TrimSpace(cfg.GameFolders[gameID])
	}
	if gameDir == "" {
		return "", errs.New(
			errs.CodeGameExeMissing,
			fmt.Sprintf("No game folder configured for %q", gameID),
			map[string]any{"gameId": gameID},
		)
	}
	gameDir = cleanOSPath(gameDir)
	info, err := os.Stat(gameDir)
	if err != nil || !info.IsDir() {
		return "", errs.New(
			errs.CodeGameExeMissing,
			fmt.Sprintf("Game folder %q does not exist", gameDir),
			map[string]any{"gameId": gameID, "path": gameDir},
		)
	}
	return gameDir, nil
}

func deployModFiles(
	tx *deployTxn,
	gameDir, backupsGameDir, vaultVersionDir string,
	files []fileSpec,
	prevFiles map[string]state.DeployedFile,
	existingBackups map[string]state.BackupEntry,
	pendingBackups map[string]state.BackupEntry,
	isReenable bool,
	updateInPlace bool,
) ([]state.DeployedFile, error) {
	deployed := make([]state.DeployedFile, 0, len(files))

	for _, f := range files {
		key := state.NormalizePathKey(f.RelPath)
		srcPath := filepath.Join(vaultVersionDir, filepath.FromSlash(f.RelPath))
		dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))

		srcInfo, err := os.Stat(srcPath)
		if err != nil || !srcInfo.Mode().IsRegular() {
			return nil, errs.New(
				errs.CodeNotFound,
				fmt.Sprintf("Staged vault file missing: %q", f.RelPath),
				map[string]any{"path": f.RelPath},
			)
		}

		dstInfo, statErr := os.Stat(dstPath)
		existedBefore := statErr == nil
		if statErr != nil && !errors.Is(statErr, os.ErrNotExist) {
			return nil, fmt.Errorf("deploy: stat %q: %w", dstPath, statErr)
		}
		if existedBefore && dstInfo.IsDir() {
			return nil, fmt.Errorf("deploy: destination %q is a directory", f.RelPath)
		}

		_, hasExistingBackup := existingBackups[key]
		_, hasPendingBackup := pendingBackups[key]
		hasBackup := hasExistingBackup || hasPendingBackup

		// Config Preservation Rule 2: on re-enable, skip overwriting only when DisableMod
		// intentionally left a user-modified preserved config file in place.
		if isReenable && existedBefore && f.Preserve {
			if prev, ok := prevFiles[key]; ok && prev.PreservedOnDisable {
				deployed = append(deployed, state.DeployedFile{
					RelPath:            f.RelPath,
					SHA256:             f.SHA256,
					Size:               f.Size,
					BackedUp:           hasBackup,
					Preserve:           true,
					PreservedOnDisable: true,
				})
				continue
			}
		}

		var (
			bakPath          string
			createdBackup    bool
			prevSnapshotPath string
		)
		if existedBefore {
			_, ownedBySelf := prevFiles[key]
			if !hasBackup && !(updateInPlace && ownedBySelf) {
				if err := os.MkdirAll(backupsGameDir, 0o755); err != nil {
					return nil, fmt.Errorf("deploy: create backups dir: %w", err)
				}
				bakName := state.BackupFilename(f.RelPath)
				bakPath = filepath.Join(backupsGameDir, bakName)
				origSHA, origSize, err := hashFile(dstPath)
				if err != nil {
					return nil, fmt.Errorf("deploy: hash original %q: %w", f.RelPath, err)
				}
				if err := copyFileAtomic(dstPath, bakPath); err != nil {
					return nil, fmt.Errorf("deploy: back up %q: %w", f.RelPath, err)
				}
				createdBackup = true
				pendingBackups[key] = state.BackupEntry{
					RelPath:    f.RelPath,
					BackupFile: bakName,
					SHA256:     origSHA,
					Size:       origSize,
				}
				hasBackup = true
			} else {
				// Existing backup belongs to an earlier state; keep a temporary snapshot only for rollback.
				if err := os.MkdirAll(backupsGameDir, 0o755); err != nil {
					return nil, fmt.Errorf("deploy: create backups dir: %w", err)
				}
				tmpBak, err := os.CreateTemp(backupsGameDir, ".rollback-*.tmp")
				if err != nil {
					return nil, fmt.Errorf("deploy: create rollback snapshot: %w", err)
				}
				prevSnapshotPath = tmpBak.Name()
				if err := tmpBak.Close(); err != nil {
					_ = os.Remove(prevSnapshotPath)
					return nil, err
				}
				if err := copyFileAtomic(dstPath, prevSnapshotPath); err != nil {
					_ = os.Remove(prevSnapshotPath)
					return nil, fmt.Errorf("deploy: snapshot %q: %w", f.RelPath, err)
				}
				tx.tempFiles = append(tx.tempFiles, prevSnapshotPath)
			}
		}

		if err := copyFileAtomic(srcPath, dstPath); err != nil {
			if createdBackup {
				_ = os.Remove(bakPath)
				delete(pendingBackups, key)
			}
			return nil, fmt.Errorf("deploy: copy %q: %w", f.RelPath, err)
		}

		switch {
		case !existedBefore:
			capturedDst := dstPath
			tx.rollbacks = append(tx.rollbacks, func() {
				_ = os.Remove(capturedDst)
				pruneEmptyDirs(capturedDst, gameDir)
			})
		case createdBackup:
			capturedDst, capturedBak, capturedKey := dstPath, bakPath, key
			tx.rollbacks = append(tx.rollbacks, func() {
				if err := copyFileAtomic(capturedBak, capturedDst); err == nil {
					_ = os.Remove(capturedBak)
					delete(pendingBackups, capturedKey)
				}
			})
		default:
			capturedDst, capturedSnap := dstPath, prevSnapshotPath
			tx.rollbacks = append(tx.rollbacks, func() {
				_ = copyFileAtomic(capturedSnap, capturedDst)
			})
		}

		deployed = append(deployed, state.DeployedFile{
			RelPath:  f.RelPath,
			SHA256:   f.SHA256,
			Size:     f.Size,
			BackedUp: hasBackup,
			Preserve: f.Preserve,
		})
	}

	return deployed, nil
}

type undeployOutcome struct {
	updatedFiles       []state.DeployedFile
	deletedBackupKeys  []string
	deletedBackupPaths []string
}

func undeployModFiles(
	gameDir, backupsGameDir string,
	mod *state.InstalledMod,
	gs *state.GameState,
	skipRestore map[string]bool,
	removeModifiedConfigs bool,
) (undeployOutcome, error) {
	outcome := undeployOutcome{
		updatedFiles: make([]state.DeployedFile, len(mod.Files)),
	}
	copy(outcome.updatedFiles, mod.Files)

	for i, f := range mod.Files {
		key := state.NormalizePathKey(f.RelPath)
		dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))

		_, statErr := os.Stat(dstPath)
		fileExists := statErr == nil
		if statErr != nil && !errors.Is(statErr, os.ErrNotExist) {
			return outcome, fmt.Errorf("deploy: stat %q: %w", f.RelPath, statErr)
		}

		if fileExists && f.Preserve && !removeModifiedConfigs {
			curSHA, _, err := hashFile(dstPath)
			if err != nil {
				return outcome, fmt.Errorf("deploy: hash %q: %w", f.RelPath, err)
			}
			isModified := !strings.EqualFold(curSHA, f.SHA256)
			if isModified {
				// If a previous DisableMod already restored the backup before failing on a later file,
				// treat the restored backup bytes as unmodified on retry rather than a user edit.
				if bak, hasBak := gs.Backups[key]; hasBak && strings.EqualFold(curSHA, bak.SHA256) {
					isModified = false
				}
			}
			if isModified {
				// Preserve user-modified config file and do not restore backup over it.
				outcome.updatedFiles[i].PreservedOnDisable = true
				continue
			}
		}

		outcome.updatedFiles[i].PreservedOnDisable = false

		if !skipRestore[key] {
			if bak, ok := gs.Backups[key]; ok && !otherEnabledOwns(gs, mod.ID, key) {
				bakPath := filepath.Join(backupsGameDir, bak.BackupFile)
				_, bakErr := os.Stat(bakPath)
				if bakErr == nil {
					// Atomically replace dstPath while keeping bakPath on disk until state.json commits.
					if err := copyFileAtomic(bakPath, dstPath); err != nil {
						return outcome, fmt.Errorf("deploy: restore backup for %q: %w", f.RelPath, err)
					}
					outcome.deletedBackupKeys = append(outcome.deletedBackupKeys, key)
					outcome.deletedBackupPaths = append(outcome.deletedBackupPaths, bakPath)
					continue
				}
				if !errors.Is(bakErr, os.ErrNotExist) {
					return outcome, fmt.Errorf("deploy: stat backup %q: %w", bak.BackupFile, bakErr)
				}
				outcome.deletedBackupKeys = append(outcome.deletedBackupKeys, key)
			}
		}

		if fileExists {
			if err := os.Remove(dstPath); err != nil {
				return outcome, fmt.Errorf("deploy: remove %q: %w", f.RelPath, err)
			}
			pruneEmptyDirs(dstPath, gameDir)
		}
	}
	return outcome, nil
}

func checkCollisions(gs *state.GameState, plan []plannedMod, ignoreModIDs map[string]bool) error {
	owners := make(map[string]string)
	for id, m := range gs.Mods {
		if m == nil || !m.Enabled || ignoreModIDs[id] {
			continue
		}
		for _, f := range m.Files {
			owners[state.NormalizePathKey(f.RelPath)] = id
		}
	}

	for _, pm := range plan {
		for _, f := range pm.files {
			key := state.NormalizePathKey(f.RelPath)
			if owner, exists := owners[key]; exists && owner != pm.id {
				return errs.New(
					errs.CodeConflict,
					fmt.Sprintf("File conflict on %q: already owned by %q", f.RelPath, owner),
					map[string]any{
						"modId":         pm.id,
						"conflictModId": owner,
						"path":          f.RelPath,
					},
				)
			}
			owners[key] = pm.id
		}
	}
	return nil
}

func buildInstallPlan(cat *catalog.Catalog, gameID, targetModID string) ([]catalog.Mod, error) {
	modsByID := make(map[string]catalog.Mod, len(cat.Mods))
	for _, m := range cat.Mods {
		modsByID[m.ID] = m
	}

	color := make(map[string]uint8)
	var plan []catalog.Mod
	var visit func(id string) error
	visit = func(id string) error {
		switch color[id] {
		case 2:
			return nil
		case 1:
			return errs.New(errs.CodeValidation, fmt.Sprintf("Cyclic dependency detected involving %q", id), map[string]any{"modId": id})
		}
		m, ok := modsByID[id]
		if !ok {
			return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q not found in catalog", id), map[string]any{"modId": id})
		}
		if m.GameID != gameID {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Mod %q belongs to game %q, not %q", id, m.GameID, gameID),
				map[string]any{"modId": id, "gameId": m.GameID},
			)
		}
		if m.UnsupportedStrategy {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Mod %q uses unsupported install strategy %q", id, m.Install.Type),
				map[string]any{"modId": id, "installType": m.Install.Type},
			)
		}
		color[id] = 1
		for _, depID := range m.Requires {
			if err := visit(depID); err != nil {
				return err
			}
		}
		color[id] = 2
		plan = append(plan, m)
		return nil
	}

	if err := visit(targetModID); err != nil {
		return nil, err
	}
	return plan, nil
}

// findEnabledDependents returns all transitive enabled dependents of targetModID in reverse topological order.
func findEnabledDependents(gs *state.GameState, targetModID string) []string {
	return findDependents(gs, targetModID, true)
}

// findDependents returns all transitive dependents of targetModID in reverse topological order.
func findDependents(gs *state.GameState, targetModID string, enabledOnly bool) []string {
	revDeps := make(map[string][]string)
	for id, m := range gs.Mods {
		if m == nil || (enabledOnly && !m.Enabled) {
			continue
		}
		for _, depID := range m.Requires {
			revDeps[depID] = append(revDeps[depID], id)
		}
	}
	for k := range revDeps {
		sort.Strings(revDeps[k])
	}

	visited := make(map[string]bool)
	var order []string
	var visit func(id string)
	visit = func(id string) {
		for _, dep := range revDeps[id] {
			if visited[dep] {
				continue
			}
			visited[dep] = true
			visit(dep)
			order = append(order, dep)
		}
	}
	visited[targetModID] = true
	visit(targetModID)
	return order
}

// findTransitiveDepsForEnable returns disabled dependencies + target in topological order,
// alongside the lists of disabled and not-installed transitive dependencies.
func findTransitiveDepsForEnable(gs *state.GameState, targetModID string) (order, disabled, notInstalled []string) {
	visited := make(map[string]bool)
	missingSeen := make(map[string]bool)

	var visit func(id string)
	visit = func(id string) {
		if visited[id] {
			return
		}
		m := gs.Mods[id]
		if m == nil {
			if !missingSeen[id] {
				missingSeen[id] = true
				notInstalled = append(notInstalled, id)
			}
			return
		}
		visited[id] = true
		for _, depID := range m.Requires {
			visit(depID)
		}
		if !m.Enabled {
			order = append(order, id)
			if id != targetModID {
				disabled = append(disabled, id)
			}
		}
	}
	visit(targetModID)
	return order, disabled, notInstalled
}

func detectUnmanagedBepInEx(gameDir string, gs *state.GameState) bool {
	for _, m := range gs.Mods {
		if m == nil {
			continue
		}
		if strings.EqualFold(m.Role, "framework") {
			return false
		}
		for _, f := range m.Files {
			if strings.HasPrefix(state.NormalizePathKey(f.RelPath), "bepinex/") {
				return false
			}
		}
	}
	entries, err := os.ReadDir(gameDir)
	if err != nil {
		return false
	}
	for _, entry := range entries {
		if entry.IsDir() && strings.EqualFold(entry.Name(), "bepinex") {
			return true
		}
	}
	return false
}

func findCatalogGame(cat *catalog.Catalog, gameID string) (*catalog.Game, error) {
	for i := range cat.Games {
		if cat.Games[i].ID == gameID {
			return &cat.Games[i], nil
		}
	}
	return nil, errs.New(errs.CodeNotFound, fmt.Sprintf("Game %q not found in catalog", gameID), map[string]any{"gameId": gameID})
}

func otherEnabledOwns(gs *state.GameState, excludeModID, key string) bool {
	for id, m := range gs.Mods {
		if id == excludeModID || m == nil || !m.Enabled {
			continue
		}
		for _, f := range m.Files {
			if state.NormalizePathKey(f.RelPath) == key {
				return true
			}
		}
	}
	return false
}

func hasEnabledMods(gs *state.GameState) bool {
	for _, m := range gs.Mods {
		if m != nil && m.Enabled {
			return true
		}
	}
	return false
}

func vaultDirExists(dir string) bool {
	info, err := os.Stat(dir)
	return err == nil && info.IsDir()
}

func verifyGameExecutable(det *steam.Detector, dir, executable string) bool {
	if det != nil {
		return det.VerifyFolder(dir, executable)
	}
	if strings.TrimSpace(dir) == "" || strings.TrimSpace(executable) == "" {
		return false
	}
	exePath := filepath.Join(cleanOSPath(dir), filepath.FromSlash(strings.TrimSpace(executable)))
	info, err := os.Stat(exePath)
	return err == nil && info.Mode().IsRegular()
}

func copyFileAtomic(src, dst string) error {
	dstDir := filepath.Dir(dst)
	if err := os.MkdirAll(dstDir, 0o755); err != nil {
		return err
	}

	in, err := os.Open(src)
	if err != nil {
		return err
	}
	inClosed := false
	defer func() {
		if !inClosed {
			_ = in.Close()
		}
	}()

	tmp, err := os.CreateTemp(dstDir, filepath.Base(dst)+".*.tmp")
	if err != nil {
		return err
	}
	tmpPath := tmp.Name()
	tmpClosed := false
	cleanup := true
	defer func() {
		if !tmpClosed {
			_ = tmp.Close()
		}
		if cleanup {
			_ = os.Remove(tmpPath)
		}
	}()

	if _, err := io.Copy(tmp, in); err != nil {
		return err
	}
	if err := tmp.Sync(); err != nil {
		return err
	}
	if err := tmp.Close(); err != nil {
		tmpClosed = true
		return err
	}
	tmpClosed = true

	if err := in.Close(); err != nil {
		inClosed = true
		return err
	}
	inClosed = true

	if err := os.Chmod(tmpPath, 0o644); err != nil {
		return err
	}
	if err := os.Rename(tmpPath, dst); err != nil {
		return err
	}
	cleanup = false
	return nil
}

func hashFile(path string) (string, int64, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", 0, err
	}
	hasher := sha256.New()
	n, copyErr := io.Copy(hasher, f)
	closeErr := f.Close()
	if copyErr != nil {
		return "", 0, copyErr
	}
	if closeErr != nil {
		return "", 0, closeErr
	}
	return hex.EncodeToString(hasher.Sum(nil)), n, nil
}

func pruneEmptyDirs(filePath, gameRoot string) {
	rootClean := filepath.Clean(gameRoot)
	dir := filepath.Dir(filepath.Clean(filePath))
	for {
		if samePath(dir, rootClean) {
			return
		}
		rel, err := filepath.Rel(rootClean, dir)
		if err != nil || rel == "." || strings.HasPrefix(rel, "..") {
			return
		}
		entries, err := os.ReadDir(dir)
		if err != nil || len(entries) > 0 {
			return
		}
		if err := os.Remove(dir); err != nil {
			return
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return
		}
		dir = parent
	}
}

func cleanOSPath(p string) string {
	trimmed := strings.TrimSpace(p)
	if trimmed == "" {
		return ""
	}
	return filepath.Clean(filepath.FromSlash(trimmed))
}

func samePath(a, b string) bool {
	ca := filepath.Clean(a)
	cb := filepath.Clean(b)
	if runtime.GOOS == "windows" {
		return strings.EqualFold(ca, cb)
	}
	return ca == cb
}

func isSafeDownloadExt(ext string) bool {
	if len(ext) < 2 || len(ext) > 16 || ext[0] != '.' {
		return false
	}
	for i := 1; i < len(ext); i++ {
		c := ext[i]
		if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_') {
			return false
		}
	}
	return true
}

func nowRFC3339() string {
	return time.Now().UTC().Format(time.RFC3339)
}
