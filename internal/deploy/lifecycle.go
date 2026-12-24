package deploy

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
	"github.com/renreirin/Rainstaller/internal/vault"
)

// UpdateAllResult reports which mods updated successfully and per-mod failures.
type UpdateAllResult struct {
	Updated []string                  `json:"updated"`
	Failed  map[string]*errs.AppError `json:"failed,omitempty"`
}

// UpdateMod stages the catalog version into the vault before touching the current install.
// Enabled mods swap files atomically (preserving modified configs and keeping backups for
// paths remaining in the new version); disabled mods update their manifest and vault dir only.
func (e *Engine) UpdateMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) error {
	if cat == nil {
		return errs.New(errs.CodeValidation, "Catalog is empty")
	}
	if err := ctx.Err(); err != nil {
		return errs.New(errs.CodeCancelled, fmt.Sprintf("Update cancelled for %q", modID), map[string]any{"modId": modID})
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	return e.updateModLocked(ctx, cat, gameID, modID)
}

func (e *Engine) updateModLocked(ctx context.Context, cat *catalog.Catalog, gameID, modID string) error {
	if err := ctx.Err(); err != nil {
		return errs.New(errs.CodeCancelled, fmt.Sprintf("Update cancelled for %q", modID), map[string]any{"modId": modID})
	}

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return err
	}
	gs := st.EnsureGame(gameID)

	existing := gs.Mods[modID]
	if existing == nil {
		return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}

	cm, err := findCatalogMod(cat, gameID, modID)
	if err != nil {
		return err
	}
	if cm.UnsupportedStrategy {
		return errs.New(
			errs.CodeValidation,
			fmt.Sprintf("Mod %q uses unsupported install strategy %q", cm.ID, cm.Install.Type),
			map[string]any{"modId": cm.ID, "installType": cm.Install.Type},
		)
	}

	var gameDir string
	if existing.Enabled {
		gameDir, err = e.resolveDeployedGameDir(cfg, gs, gameID)
		if err != nil {
			return err
		}
	}

	v := e.vaultFor(cfg)
	backupsGameDir := e.backupsDir(cfg, gameID)
	oldVersion := existing.Version
	newVersionDir := v.ModVersionDir(gameID, modID, cm.Version)
	hadVersion := vaultDirExists(newVersionDir)

	if err := os.MkdirAll(v.Root(), 0o755); err != nil {
		return fmt.Errorf("deploy: create vault root: %w", err)
	}
	tmpDir, err := os.MkdirTemp(v.Root(), ".dl-*")
	if err != nil {
		return fmt.Errorf("deploy: create download temp dir: %w", err)
	}
	defer os.RemoveAll(tmpDir)

	// When the target version dir already exists (e.g. same-version update or leftover dir),
	// stage into a temp sibling vault inside v.Root() so aborts never clobber the existing vault.
	stageVault := v
	if hadVersion {
		stageVault = vault.New(filepath.Join(tmpDir, "stage-vault"), vault.ExtractLimits{})
	}
	stagedVersionDir := stageVault.ModVersionDir(gameID, modID, cm.Version)

	// Stage the new version completely before touching the installed files or state.
	staged, err := e.stageModVersion(ctx, gameID, stageVault, cm, tmpDir)
	if err != nil {
		e.emitOp(gameID, modID, "error", 0, err.Error())
		return err
	}
	cleanupStaged := func() {
		if !hadVersion {
			_ = os.RemoveAll(newVersionDir)
		}
	}

	now := nowRFC3339()

	if !existing.Enabled {
		prevByKey := make(map[string]state.DeployedFile, len(existing.Files))
		for _, f := range existing.Files {
			prevByKey[state.NormalizePathKey(f.RelPath)] = f
		}
		newFiles := make([]state.DeployedFile, len(staged))
		for i, sf := range staged {
			key := state.NormalizePathKey(sf.RelPath)
			_, hasBackup := gs.Backups[key]
			df := state.DeployedFile{
				RelPath:  sf.RelPath,
				SHA256:   sf.SHA256,
				Size:     sf.Size,
				BackedUp: hasBackup,
				Preserve: sf.Preserve,
			}
			// Keep PreservedOnDisable while recording the new staged vault hash/size.
			if prev, ok := prevByKey[key]; ok && sf.Preserve && prev.PreservedOnDisable {
				df.PreservedOnDisable = true
			}
			newFiles[i] = df
		}

		commitVault, rollbackVault := func() {}, func() {}
		if hadVersion {
			commitVault, rollbackVault, err = swapVaultDir(stagedVersionDir, newVersionDir)
			if err != nil {
				e.emitOp(gameID, modID, "error", 75, err.Error())
				return err
			}
		}

		if err := e.stateStore.Update(func(cur *state.State) error {
			curGS := cur.EnsureGame(gameID)
			curMod := curGS.Mods[modID]
			if curMod == nil {
				return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
			}
			curMod.Name = cm.Name
			curMod.Version = cm.Version
			curMod.Role = cm.Role
			curMod.Requires = append([]string(nil), cm.Requires...)
			curMod.Files = newFiles
			curMod.Status = "ok"
			curMod.UpdatedAt = now
			return nil
		}); err != nil {
			rollbackVault()
			cleanupStaged()
			return err
		}

		commitVault()
		if oldVersion != cm.Version {
			_ = v.RemoveVersion(gameID, modID, oldVersion)
		}
		e.emit("state:changed", map[string]any{"gameId": gameID})
		e.emitOp(gameID, modID, "done", 100, "Update complete")
		return nil
	}

	newSpecs := make([]fileSpec, len(staged))
	newKeySet := make(map[string]bool, len(staged))
	for i, sf := range staged {
		newSpecs[i] = fileSpec{RelPath: sf.RelPath, SHA256: sf.SHA256, Size: sf.Size, Preserve: sf.Preserve}
		newKeySet[state.NormalizePathKey(sf.RelPath)] = true
	}

	plan := []plannedMod{{id: modID, files: newSpecs}}
	if err := checkCollisions(gs, plan, map[string]bool{modID: true}); err != nil {
		cleanupStaged()
		e.emitOp(gameID, modID, "error", 0, err.Error())
		return err
	}

	prevFiles := make(map[string]state.DeployedFile, len(existing.Files))
	var oldOnlyFiles []state.DeployedFile
	for _, f := range existing.Files {
		key := state.NormalizePathKey(f.RelPath)
		pf := f
		pf.PreservedOnDisable = false
		if newKeySet[key] && f.Preserve {
			dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))
			if info, statErr := os.Stat(dstPath); statErr == nil && info.Mode().IsRegular() {
				curSHA, _, hashErr := hashFile(dstPath)
				if hashErr != nil {
					cleanupStaged()
					return fmt.Errorf("deploy: hash %q: %w", f.RelPath, hashErr)
				}
				isModified := !strings.EqualFold(curSHA, f.SHA256)
				if isModified {
					if bak, hasBak := gs.Backups[key]; hasBak && strings.EqualFold(curSHA, bak.SHA256) {
						isModified = false
					}
				}
				if isModified {
					pf.PreservedOnDisable = true
				}
			}
		}
		prevFiles[key] = pf
		if !newKeySet[key] {
			oldOnlyFiles = append(oldOnlyFiles, f)
		}
	}

	tx := &deployTxn{}
	pendingBackups := make(map[string]state.BackupEntry)

	e.emitOp(gameID, modID, "updating", 50, fmt.Sprintf("Updating %s to %s", modID, cm.Version))

	// Deploy new/shared files in place first so any failure (e.g. locked file or blocking dir)
	// rolls back cleanly without deleting old-only files or backups.
	deployedFiles, err := deployModFiles(tx, gameDir, backupsGameDir, stagedVersionDir, newSpecs, prevFiles, gs.Backups, pendingBackups, true, true)
	if err != nil {
		tx.rollback()
		cleanupStaged()
		e.emitOp(gameID, modID, "error", 50, err.Error())
		return err
	}

	// Snapshot old-only paths before removing/restoring them so late failures roll back cleanly.
	oldOnlyRollbacks, err := snapshotOldOnlyFiles(gameDir, tmpDir, oldOnlyFiles)
	if err != nil {
		tx.rollback()
		cleanupStaged()
		e.emitOp(gameID, modID, "error", 75, err.Error())
		return err
	}

	var outcome undeployOutcome
	if len(oldOnlyFiles) > 0 {
		oldOnlyMod := &state.InstalledMod{ID: modID, Files: oldOnlyFiles}
		outcome, err = undeployModFiles(gameDir, backupsGameDir, oldOnlyMod, gs, nil, false)
		if err != nil {
			restoreOldOnlySnapshots(oldOnlyRollbacks, gameDir)
			tx.rollback()
			cleanupStaged()
			e.emitOp(gameID, modID, "error", 75, err.Error())
			return err
		}
	}

	commitVault, rollbackVault := func() {}, func() {}
	if hadVersion {
		commitVault, rollbackVault, err = swapVaultDir(stagedVersionDir, newVersionDir)
		if err != nil {
			restoreOldOnlySnapshots(oldOnlyRollbacks, gameDir)
			tx.rollback()
			e.emitOp(gameID, modID, "error", 90, err.Error())
			return err
		}
	}

	if err := e.stateStore.Update(func(cur *state.State) error {
		curGS := cur.EnsureGame(gameID)
		curMod := curGS.Mods[modID]
		if curMod == nil {
			return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
		}
		for _, key := range outcome.deletedBackupKeys {
			delete(curGS.Backups, key)
		}
		for k, entry := range pendingBackups {
			curGS.Backups[k] = entry
		}
		curMod.Name = cm.Name
		curMod.Version = cm.Version
		curMod.Role = cm.Role
		curMod.Requires = append([]string(nil), cm.Requires...)
		curMod.Files = deployedFiles
		curMod.Status = "ok"
		curMod.UpdatedAt = now
		return nil
	}); err != nil {
		rollbackVault()
		restoreOldOnlySnapshots(oldOnlyRollbacks, gameDir)
		tx.rollback()
		cleanupStaged()
		return err
	}
	tx.cleanupTemps()
	commitVault()

	// Remove superseded backup blobs and old vault version only after state.json commits.
	for _, bakPath := range outcome.deletedBackupPaths {
		_ = os.Remove(bakPath)
	}
	if oldVersion != cm.Version {
		_ = v.RemoveVersion(gameID, modID, oldVersion)
	}

	e.emit("state:changed", map[string]any{"gameId": gameID})
	e.emitOp(gameID, modID, "done", 100, "Update complete")
	return nil
}

// UpdateAll updates all installed mods whose catalog version differs by exact string inequality,
// executing in topological dependency order.
func (e *Engine) UpdateAll(ctx context.Context, cat *catalog.Catalog, gameID string) (UpdateAllResult, error) {
	if cat == nil {
		return UpdateAllResult{}, errs.New(errs.CodeValidation, "Catalog is empty")
	}
	if err := ctx.Err(); err != nil {
		return UpdateAllResult{}, errs.New(errs.CodeCancelled, "Update cancelled")
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return UpdateAllResult{}, err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	st, err := e.stateStore.Load()
	if err != nil {
		return UpdateAllResult{}, err
	}
	gs := st.EnsureGame(gameID)

	catByID := make(map[string]catalog.Mod, len(cat.Mods))
	for _, m := range cat.Mods {
		if m.GameID == gameID {
			catByID[m.ID] = m
		}
	}

	candidates := make(map[string]catalog.Mod)
	for id, installed := range gs.Mods {
		if installed == nil {
			continue
		}
		cm, ok := catByID[id]
		if !ok {
			continue
		}
		if cm.Version != installed.Version {
			candidates[id] = cm
		}
	}

	order, err := sortModsTopo(catByID, candidates)
	if err != nil {
		return UpdateAllResult{}, err
	}

	res := UpdateAllResult{
		Updated: make([]string, 0, len(order)),
	}
	for _, id := range order {
		if err := ctx.Err(); err != nil {
			return res, errs.New(errs.CodeCancelled, "Update cancelled")
		}
		if err := e.updateModLocked(ctx, cat, gameID, id); err != nil {
			if ctx.Err() != nil {
				return res, errs.New(errs.CodeCancelled, "Update cancelled")
			}
			if res.Failed == nil {
				res.Failed = make(map[string]*errs.AppError)
			}
			if appErr, ok := errs.As(err); ok {
				res.Failed[id] = appErr
			} else {
				res.Failed[id] = errs.New(errs.CodeValidation, err.Error())
			}
			continue
		}
		res.Updated = append(res.Updated, id)
	}

	return res, nil
}

// UninstallMod removes a mod (and transitive installed dependents when cascade=true) in reverse
// topological order, removes vault payloads, and deletes state entries.
// When removeModifiedConfigs is true, user-modified preserved configs are removed (or restored
// from backup if one exists) for both enabled and disabled mods.
func (e *Engine) UninstallMod(ctx context.Context, gameID, modID string, cascade, removeModifiedConfigs bool) ([]string, error) {
	if err := ctx.Err(); err != nil {
		return nil, errs.New(errs.CodeCancelled, fmt.Sprintf("Uninstall cancelled for %q", modID), map[string]any{"modId": modID})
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

	if gs.Mods[modID] == nil {
		return nil, errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}

	dependents := findDependents(gs, modID, false)
	if len(dependents) > 0 && !cascade {
		return nil, errs.New(
			errs.CodeDependents,
			fmt.Sprintf("Cannot uninstall %q because installed mods depend on it: %s", modID, strings.Join(dependents, ", ")),
			map[string]any{
				"modId":      modID,
				"dependents": dependents,
			},
		)
	}

	order := append(append([]string(nil), dependents...), modID)

	needsGameDir := false
	for _, id := range order {
		if m := gs.Mods[id]; m != nil && m.Enabled {
			needsGameDir = true
			break
		}
	}
	gameDir, gameDirErr := e.resolveDeployedGameDir(cfg, gs, gameID)
	if needsGameDir && gameDirErr != nil {
		return nil, gameDirErr
	}

	v := e.vaultFor(cfg)
	backupsGameDir := e.backupsDir(cfg, gameID)
	uninstalled := make([]string, 0, len(order))

	for i, id := range order {
		m := gs.Mods[id]
		if m == nil {
			continue
		}
		pct := float64(i) * 100 / float64(len(order))
		e.emitOp(gameID, id, "uninstalling", pct, fmt.Sprintf("Uninstalling %s", id))

		var outcome undeployOutcome
		if m.Enabled {
			outcome, err = undeployModFiles(gameDir, backupsGameDir, m, gs, nil, removeModifiedConfigs)
			if err != nil {
				e.emitOp(gameID, id, "error", pct, err.Error())
				return uninstalled, err
			}
		} else if removeModifiedConfigs && gameDirErr == nil {
			// Only touch preserved configs left behind on disable so restored original backups are never deleted.
			var preserved []state.DeployedFile
			for _, f := range m.Files {
				if f.Preserve && f.PreservedOnDisable {
					preserved = append(preserved, f)
				}
			}
			if len(preserved) > 0 {
				outcome, err = undeployModFiles(gameDir, backupsGameDir, &state.InstalledMod{ID: id, Files: preserved}, gs, nil, true)
				if err != nil {
					e.emitOp(gameID, id, "error", pct, err.Error())
					return uninstalled, err
				}
			}
		}

		if err := e.stateStore.Update(func(cur *state.State) error {
			curGS := cur.EnsureGame(gameID)
			delete(curGS.Mods, id)
			for _, key := range outcome.deletedBackupKeys {
				delete(curGS.Backups, key)
			}
			return nil
		}); err != nil {
			return uninstalled, err
		}

		for _, bakPath := range outcome.deletedBackupPaths {
			_ = os.Remove(bakPath)
		}
		_ = v.RemoveMod(gameID, id)

		delete(gs.Mods, id)
		for _, key := range outcome.deletedBackupKeys {
			delete(gs.Backups, key)
		}

		e.emit("state:changed", map[string]any{"gameId": gameID})
		uninstalled = append(uninstalled, id)
	}

	e.emitOp(gameID, modID, "done", 100, "Uninstall complete")
	return uninstalled, nil
}

type oldOnlyRollback struct {
	dstPath  string
	snapPath string
	existed  bool
}

func snapshotOldOnlyFiles(gameDir, tmpDir string, files []state.DeployedFile) ([]oldOnlyRollback, error) {
	if len(files) == 0 {
		return nil, nil
	}
	snaps := make([]oldOnlyRollback, 0, len(files))
	for _, f := range files {
		dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))
		info, err := os.Stat(dstPath)
		if err != nil {
			if os.IsNotExist(err) {
				snaps = append(snaps, oldOnlyRollback{dstPath: dstPath, existed: false})
				continue
			}
			return nil, fmt.Errorf("deploy: stat %q: %w", f.RelPath, err)
		}
		if !info.Mode().IsRegular() {
			continue
		}
		tf, err := os.CreateTemp(tmpDir, "oldonly-*.snap")
		if err != nil {
			return nil, fmt.Errorf("deploy: snapshot %q: %w", f.RelPath, err)
		}
		snapPath := tf.Name()
		if err := tf.Close(); err != nil {
			_ = os.Remove(snapPath)
			return nil, err
		}
		if err := copyFileAtomic(dstPath, snapPath); err != nil {
			_ = os.Remove(snapPath)
			return nil, fmt.Errorf("deploy: snapshot %q: %w", f.RelPath, err)
		}
		snaps = append(snaps, oldOnlyRollback{dstPath: dstPath, snapPath: snapPath, existed: true})
	}
	return snaps, nil
}

func restoreOldOnlySnapshots(snaps []oldOnlyRollback, gameDir string) {
	for i := len(snaps) - 1; i >= 0; i-- {
		s := snaps[i]
		if s.existed {
			_ = copyFileAtomic(s.snapPath, s.dstPath)
		} else {
			_ = os.Remove(s.dstPath)
			pruneEmptyDirs(s.dstPath, gameDir)
		}
	}
}

func findCatalogMod(cat *catalog.Catalog, gameID, modID string) (catalog.Mod, error) {
	for _, m := range cat.Mods {
		if m.ID != modID {
			continue
		}
		if m.GameID != gameID {
			return catalog.Mod{}, errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Mod %q belongs to game %q, not %q", modID, m.GameID, gameID),
				map[string]any{"modId": modID, "gameId": m.GameID},
			)
		}
		return m, nil
	}
	return catalog.Mod{}, errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q not found in catalog", modID), map[string]any{"modId": modID})
}

func swapVaultDir(stagedDir, targetDir string) (commit, rollback func(), err error) {
	if _, err := os.Stat(targetDir); errors.Is(err, os.ErrNotExist) {
		if err := os.Rename(stagedDir, targetDir); err != nil {
			return nil, nil, err
		}
		return func() {}, func() { _ = os.RemoveAll(targetDir) }, nil
	} else if err != nil {
		return nil, nil, fmt.Errorf("deploy: stat vault target dir: %w", err)
	}

	var rnd [8]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return nil, nil, fmt.Errorf("deploy: random suffix: %w", err)
	}
	backupDir := filepath.Join(filepath.Dir(targetDir), ".update-bak-"+hex.EncodeToString(rnd[:]))
	if err := os.Rename(targetDir, backupDir); err != nil {
		return nil, nil, fmt.Errorf("deploy: move existing vault dir aside: %w", err)
	}
	if err := os.Rename(stagedDir, targetDir); err != nil {
		_ = os.Rename(backupDir, targetDir)
		return nil, nil, fmt.Errorf("deploy: promote staged vault dir: %w", err)
	}
	return func() { _ = os.RemoveAll(backupDir) }, func() {
		_ = os.RemoveAll(targetDir)
		_ = os.Rename(backupDir, targetDir)
	}, nil
}

func sortModsTopo(allMods, candidates map[string]catalog.Mod) ([]string, error) {
	ids := make([]string, 0, len(candidates))
	for id := range candidates {
		ids = append(ids, id)
	}
	sort.Strings(ids)

	color := make(map[string]uint8, len(allMods))
	order := make([]string, 0, len(candidates))
	var visit func(id string) error
	visit = func(id string) error {
		switch color[id] {
		case 2:
			return nil
		case 1:
			return errs.New(errs.CodeValidation, fmt.Sprintf("Cyclic dependency detected involving %q", id), map[string]any{"modId": id})
		}
		m, ok := allMods[id]
		if !ok {
			return nil
		}
		color[id] = 1
		deps := append([]string(nil), m.Requires...)
		sort.Strings(deps)
		for _, depID := range deps {
			if err := visit(depID); err != nil {
				return err
			}
		}
		color[id] = 2
		if _, inCandidates := candidates[id]; inCandidates {
			order = append(order, id)
		}
		return nil
	}
	for _, id := range ids {
		if err := visit(id); err != nil {
			return nil, err
		}
	}
	return order, nil
}
