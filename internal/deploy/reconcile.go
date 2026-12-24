package deploy

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
)

// VerifyResult reports deep SHA-256 integrity checks for a single installed mod.
type VerifyResult struct {
	OK              bool     `json:"ok"`
	Missing         []string `json:"missing,omitempty"`
	Corrupted       []string `json:"corrupted,omitempty"`
	VaultMissing    bool     `json:"vaultMissing"`
	ModifiedConfigs []string `json:"modifiedConfigs,omitempty"`
}

// ReconcileGame performs a fast os.Stat check (existence and size) across all non-preserved
// deployed files and confirms each mod's vault directory exists, persisting Status only if changed.
func (e *Engine) ReconcileGame(gameID string) (*state.GameState, error) {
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
	if len(gs.Mods) == 0 {
		return gs, nil
	}

	v := e.vaultFor(cfg)
	gameDir := cleanOSPath(gs.DeployedRoot)
	if gameDir == "" {
		gameDir = cleanOSPath(cfg.GameFolders[gameID])
	}

	updates := make(map[string]string)
	for id, m := range gs.Mods {
		if m == nil {
			continue
		}
		newStatus := "ok"
		if !vaultDirExists(v.ModVersionDir(gameID, m.ID, m.Version)) {
			newStatus = "missing-vault"
		} else if m.Enabled {
			for _, f := range m.Files {
				if f.Preserve {
					continue
				}
				if gameDir == "" {
					newStatus = "drifted"
					break
				}
				dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))
				info, statErr := os.Stat(dstPath)
				if statErr != nil || !info.Mode().IsRegular() || info.Size() != f.Size {
					newStatus = "drifted"
					break
				}
			}
		}
		if m.Status != newStatus {
			updates[id] = newStatus
			m.Status = newStatus
		}
	}

	if len(updates) > 0 {
		if err := e.stateStore.Update(func(cur *state.State) error {
			curGS := cur.EnsureGame(gameID)
			for id, status := range updates {
				if curMod := curGS.Mods[id]; curMod != nil {
					curMod.Status = status
				}
			}
			return nil
		}); err != nil {
			return nil, err
		}
	}

	return gs, nil
}

// VerifyModIntegrity computes full SHA-256 hashes for both vault and deployed files,
// reporting user-modified preserved configs separately without failing OK.
func (e *Engine) VerifyModIntegrity(gameID, modID string) (VerifyResult, error) {
	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return VerifyResult{}, err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return VerifyResult{}, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return VerifyResult{}, err
	}
	gs := st.EnsureGame(gameID)
	m := gs.Mods[modID]
	if m == nil {
		return VerifyResult{}, errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}

	v := e.vaultFor(cfg)
	versionDir := v.ModVersionDir(gameID, m.ID, m.Version)
	res := VerifyResult{
		VaultMissing: !vaultDirExists(versionDir),
	}
	gameDir := cleanOSPath(gs.DeployedRoot)
	if gameDir == "" {
		gameDir = cleanOSPath(cfg.GameFolders[gameID])
	}

	corruptedSeen := make(map[string]bool)
	addCorrupted := func(rel string) {
		key := state.NormalizePathKey(rel)
		if !corruptedSeen[key] {
			corruptedSeen[key] = true
			res.Corrupted = append(res.Corrupted, rel)
		}
	}

	for _, f := range m.Files {
		if !res.VaultMissing {
			vaultPath := filepath.Join(versionDir, filepath.FromSlash(f.RelPath))
			vInfo, vErr := os.Stat(vaultPath)
			if vErr != nil || !vInfo.Mode().IsRegular() {
				res.VaultMissing = true
			} else {
				vSHA, _, hErr := hashFile(vaultPath)
				if hErr != nil || !strings.EqualFold(vSHA, f.SHA256) {
					res.VaultMissing = true
					addCorrupted(f.RelPath)
				}
			}
		}

		if !m.Enabled {
			if f.Preserve && f.PreservedOnDisable && gameDir != "" {
				dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))
				info, statErr := os.Stat(dstPath)
				if statErr == nil && info.Mode().IsRegular() {
					curSHA, _, hErr := hashFile(dstPath)
					if hErr == nil && !strings.EqualFold(curSHA, f.SHA256) {
						res.ModifiedConfigs = append(res.ModifiedConfigs, f.RelPath)
					}
				}
			}
			continue
		}
		if gameDir == "" {
			res.Missing = append(res.Missing, f.RelPath)
			continue
		}
		dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))
		info, statErr := os.Stat(dstPath)
		if statErr != nil || !info.Mode().IsRegular() {
			res.Missing = append(res.Missing, f.RelPath)
			continue
		}
		curSHA, _, hErr := hashFile(dstPath)
		if hErr != nil {
			addCorrupted(f.RelPath)
			continue
		}
		if !strings.EqualFold(curSHA, f.SHA256) {
			if f.Preserve {
				res.ModifiedConfigs = append(res.ModifiedConfigs, f.RelPath)
			} else {
				addCorrupted(f.RelPath)
			}
		}
	}

	res.OK = !res.VaultMissing && len(res.Missing) == 0 && len(res.Corrupted) == 0
	return res, nil
}

// RepairMod restores missing/corrupted vault payloads (re-downloading from cat if needed)
// and re-deploys missing or corrupted non-preserved files without overwriting existing preserved configs.
func (e *Engine) RepairMod(ctx context.Context, cat *catalog.Catalog, gameID, modID string) error {
	if err := ctx.Err(); err != nil {
		return errs.New(errs.CodeCancelled, fmt.Sprintf("Repair cancelled for %q", modID), map[string]any{"modId": modID})
	}

	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return err
	}
	gs := st.EnsureGame(gameID)
	m := gs.Mods[modID]
	if m == nil {
		return errs.New(errs.CodeNotFound, fmt.Sprintf("Mod %q is not installed for game %q", modID, gameID), map[string]any{"gameId": gameID, "modId": modID})
	}

	v := e.vaultFor(cfg)
	versionDir := v.ModVersionDir(gameID, m.ID, m.Version)
	vaultOK := vaultDirExists(versionDir)
	if vaultOK {
		for _, f := range m.Files {
			vaultPath := filepath.Join(versionDir, filepath.FromSlash(f.RelPath))
			info, statErr := os.Stat(vaultPath)
			if statErr != nil || !info.Mode().IsRegular() {
				vaultOK = false
				break
			}
			vSHA, _, hErr := hashFile(vaultPath)
			if hErr != nil || !strings.EqualFold(vSHA, f.SHA256) {
				vaultOK = false
				break
			}
		}
	}

	if !vaultOK {
		if cat == nil {
			return errs.New(errs.CodeNotFound, fmt.Sprintf("Vault missing for %q (%s) and no catalog provided for re-download", modID, m.Version), map[string]any{"gameId": gameID, "modId": modID, "version": m.Version})
		}
		cm, err := findCatalogMod(cat, gameID, modID)
		if err != nil {
			return err
		}
		if cm.Version != m.Version {
			return errs.New(
				errs.CodeNotFound,
				fmt.Sprintf("Vault missing for %q (%s); catalog serves %s", modID, m.Version, cm.Version),
				map[string]any{"gameId": gameID, "modId": modID, "installedVersion": m.Version, "catalogVersion": cm.Version},
			)
		}
		if err := os.MkdirAll(v.Root(), 0o755); err != nil {
			return fmt.Errorf("deploy: create vault root: %w", err)
		}
		tmpDir, err := os.MkdirTemp(v.Root(), ".dl-*")
		if err != nil {
			return fmt.Errorf("deploy: create download temp dir: %w", err)
		}
		defer os.RemoveAll(tmpDir)

		if _, err := e.stageModVersion(ctx, gameID, v, cm, tmpDir); err != nil {
			e.emitOp(gameID, modID, "error", 0, err.Error())
			return err
		}
	}

	if m.Enabled {
		gameDir, err := e.resolveDeployedGameDir(cfg, gs, gameID)
		if err != nil {
			return err
		}
		for i, f := range m.Files {
			srcPath := filepath.Join(versionDir, filepath.FromSlash(f.RelPath))
			dstPath := filepath.Join(gameDir, filepath.FromSlash(f.RelPath))

			info, statErr := os.Stat(dstPath)
			exists := statErr == nil && info.Mode().IsRegular()
			if f.Preserve && exists {
				// Never overwrite an existing preserved config file during repair.
				continue
			}
			needsCopy := !exists
			if exists {
				curSHA, _, hErr := hashFile(dstPath)
				needsCopy = hErr != nil || !strings.EqualFold(curSHA, f.SHA256)
			}
			if !needsCopy {
				continue
			}
			pct := float64(i) * 100 / float64(len(m.Files))
			e.emitOp(gameID, modID, "repairing", pct, fmt.Sprintf("Repairing %s", f.RelPath))
			if err := copyFileAtomic(srcPath, dstPath); err != nil {
				e.emitOp(gameID, modID, "error", pct, err.Error())
				return fmt.Errorf("deploy: repair %q: %w", f.RelPath, err)
			}
		}
	}

	now := nowRFC3339()
	if err := e.stateStore.Update(func(cur *state.State) error {
		curGS := cur.EnsureGame(gameID)
		if curMod := curGS.Mods[modID]; curMod != nil {
			curMod.Status = "ok"
			curMod.UpdatedAt = now
		}
		return nil
	}); err != nil {
		return err
	}

	e.emit("state:changed", map[string]any{"gameId": gameID})
	e.emitOp(gameID, modID, "done", 100, "Repair complete")
	return nil
}
