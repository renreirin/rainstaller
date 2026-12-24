package deploy

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
)

// StorageStats reports disk usage across vault/, backups/, and reclaimable orphan entries.
type StorageStats struct {
	VaultBytes  int64  `json:"vaultBytes"`
	BackupBytes int64  `json:"backupBytes"`
	OrphanBytes int64  `json:"orphanBytes"`
	VaultRoot   string `json:"vaultRoot"`
}

// StorageMigrateProgress reports copy/verification progress on the storage:migrate event channel.
type StorageMigrateProgress struct {
	Stage       string  `json:"stage"`
	FilesCopied int     `json:"filesCopied"`
	TotalFiles  int     `json:"totalFiles"`
	BytesCopied int64   `json:"bytesCopied"`
	TotalBytes  int64   `json:"totalBytes"`
	Percent     float64 `json:"percent"`
}

// SetGameFolder updates the configured game folder, blocking with ERR_ENABLED_MODS_EXIST
// when mods are currently enabled under a different DeployedRoot.
func (e *Engine) SetGameFolder(gameID, path string) error {
	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	cleaned := cleanOSPath(path)
	if cleaned == "" {
		return errs.New(errs.CodeValidation, "Game folder path cannot be empty", map[string]any{"gameId": gameID})
	}
	if !filepath.IsAbs(cleaned) {
		return errs.New(errs.CodeValidation, "Game folder path must be absolute", map[string]any{"gameId": gameID, "path": cleaned})
	}
	info, err := os.Stat(cleaned)
	if err != nil || !info.IsDir() {
		return errs.New(
			errs.CodeGameExeMissing,
			fmt.Sprintf("Game folder %q does not exist", cleaned),
			map[string]any{"gameId": gameID, "path": cleaned},
		)
	}

	st, err := e.stateStore.Load()
	if err != nil {
		return err
	}
	gs := st.EnsureGame(gameID)
	if hasEnabledMods(gs) && gs.DeployedRoot != "" && !samePath(gs.DeployedRoot, cleaned) {
		return errs.New(
			errs.CodeEnabledModsExist,
			fmt.Sprintf("Disable enabled mods in %q before switching to %q", gs.DeployedRoot, cleaned),
			map[string]any{"gameId": gameID, "deployedRoot": gs.DeployedRoot, "targetRoot": cleaned},
		)
	}

	if _, err := e.cfgStore.Update(config.ConfigPatch{
		GameFolders: map[string]string{gameID: cleaned},
	}); err != nil {
		return err
	}
	if !hasEnabledMods(gs) {
		if err := e.stateStore.Update(func(cur *state.State) error {
			cur.EnsureGame(gameID).DeployedRoot = cleaned
			return nil
		}); err != nil {
			return err
		}
	}

	e.emit("state:changed", map[string]any{"gameId": gameID})
	return nil
}

// ResetGameFolder clears the custom game folder override and DeployedRoot when no mods are enabled.
func (e *Engine) ResetGameFolder(gameID string) error {
	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return err
	}
	defer releaseOp()
	unlock := e.lockGame(gameID)
	defer unlock()

	st, err := e.stateStore.Load()
	if err != nil {
		return err
	}
	gs := st.EnsureGame(gameID)
	if hasEnabledMods(gs) {
		return errs.New(
			errs.CodeEnabledModsExist,
			fmt.Sprintf("Disable enabled mods in %q before resetting the game folder", gs.DeployedRoot),
			map[string]any{"gameId": gameID, "deployedRoot": gs.DeployedRoot},
		)
	}

	if _, err := e.cfgStore.Update(config.ConfigPatch{
		GameFolders: map[string]string{gameID: ""},
	}); err != nil {
		return err
	}
	if err := e.stateStore.Update(func(cur *state.State) error {
		cur.EnsureGame(gameID).DeployedRoot = ""
		return nil
	}); err != nil {
		return err
	}

	e.emit("state:changed", map[string]any{"gameId": gameID})
	return nil
}

// SetVaultRoot migrates vault/ and backups/ to newRoot (or AppData default when empty),
// verifies file count and total bytes, atomically updates config.json, and then removes old dirs.
func (e *Engine) SetVaultRoot(ctx context.Context, newRoot string) error {
	if err := ctx.Err(); err != nil {
		return errs.New(errs.CodeCancelled, "Storage migration cancelled")
	}
	releaseExcl, err := e.tryAcquireExclusive("change storage root")
	if err != nil {
		return err
	}
	defer releaseExcl()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return err
	}
	cleanedNew := cleanOSPath(newRoot)
	if cleanedNew != "" && !filepath.IsAbs(cleanedNew) {
		return errs.New(errs.CodeValidation, "Storage root path must be absolute", map[string]any{"path": cleanedNew})
	}
	newCfg := cfg
	newCfg.VaultRoot = cleanedNew

	oldVault := e.cfgStore.VaultDir(cfg)
	oldBackups := e.cfgStore.BackupsDir(cfg)
	newVault := e.cfgStore.VaultDir(newCfg)
	newBackups := e.cfgStore.BackupsDir(newCfg)
	if samePath(oldVault, newVault) && samePath(oldBackups, newBackups) {
		return nil
	}

	if isSubpathOrSame(newVault, oldVault) || isSubpathOrSame(oldVault, newVault) ||
		isSubpathOrSame(newBackups, oldBackups) || isSubpathOrSame(oldBackups, newBackups) {
		return errs.New(errs.CodeValidation, "New storage root cannot overlap the current vault or backups directory")
	}

	for _, target := range []string{newVault, newBackups} {
		empty, err := isDirAbsentOrEmpty(target)
		if err != nil {
			return err
		}
		if !empty {
			return errs.New(errs.CodeConflict, fmt.Sprintf("Target storage directory %q is not empty", target), map[string]any{"path": target})
		}
	}

	targetParent := filepath.Dir(newVault)
	if err := os.MkdirAll(targetParent, 0o755); err != nil {
		return fmt.Errorf("deploy: create new storage root: %w", err)
	}

	vaultFiles, vaultBytes, err := collectFiles(oldVault)
	if err != nil {
		return err
	}
	backupFiles, backupBytes, err := collectFiles(oldBackups)
	if err != nil {
		return err
	}
	totalFiles := len(vaultFiles) + len(backupFiles)
	totalBytes := vaultBytes + backupBytes

	tmpVault, err := os.MkdirTemp(targetParent, ".migrate-vault-*")
	if err != nil {
		return fmt.Errorf("deploy: create migration temp vault: %w", err)
	}
	tmpBackups, err := os.MkdirTemp(targetParent, ".migrate-backups-*")
	if err != nil {
		_ = os.RemoveAll(tmpVault)
		return fmt.Errorf("deploy: create migration temp backups: %w", err)
	}
	cleanupTemps := true
	defer func() {
		if cleanupTemps {
			_ = os.RemoveAll(tmpVault)
			_ = os.RemoveAll(tmpBackups)
		}
	}()

	var copiedFiles int
	var copiedBytes int64
	emitMigrate := func(stage string) {
		pct := 100.0
		if totalBytes > 0 {
			pct = float64(copiedBytes) * 100 / float64(totalBytes)
		} else if totalFiles > 0 {
			pct = float64(copiedFiles) * 100 / float64(totalFiles)
		}
		e.emit("storage:migrate", StorageMigrateProgress{
			Stage:       stage,
			FilesCopied: copiedFiles,
			TotalFiles:  totalFiles,
			BytesCopied: copiedBytes,
			TotalBytes:  totalBytes,
			Percent:     pct,
		})
	}
	emitMigrate("copying")

	copyTree := func(srcRoot, dstRoot string, items []fileEntry) error {
		for _, item := range items {
			if err := ctx.Err(); err != nil {
				return errs.New(errs.CodeCancelled, "Storage migration cancelled")
			}
			srcPath := filepath.Join(srcRoot, filepath.FromSlash(item.rel))
			dstPath := filepath.Join(dstRoot, filepath.FromSlash(item.rel))
			if err := copyFileAtomic(srcPath, dstPath); err != nil {
				return fmt.Errorf("deploy: migrate %q: %w", item.rel, err)
			}
			copiedFiles++
			copiedBytes += item.size
			emitMigrate("copying")
		}
		return nil
	}

	if err := copyTree(oldVault, tmpVault, vaultFiles); err != nil {
		return err
	}
	if err := copyTree(oldBackups, tmpBackups, backupFiles); err != nil {
		return err
	}

	emitMigrate("verifying")
	dstVaultFiles, dstVaultBytes, err := collectFiles(tmpVault)
	if err != nil {
		return err
	}
	dstBackupFiles, dstBackupBytes, err := collectFiles(tmpBackups)
	if err != nil {
		return err
	}
	if len(dstVaultFiles) != len(vaultFiles) || dstVaultBytes != vaultBytes ||
		len(dstBackupFiles) != len(backupFiles) || dstBackupBytes != backupBytes {
		return fmt.Errorf(
			"deploy: migration verification mismatch (files %d/%d, bytes %d/%d)",
			len(dstVaultFiles)+len(dstBackupFiles), totalFiles,
			dstVaultBytes+dstBackupBytes, totalBytes,
		)
	}

	vaultPromoted, backupsPromoted := false, false
	rollbackPromotion := func() {
		if backupsPromoted {
			_ = os.RemoveAll(newBackups)
		}
		if vaultPromoted {
			_ = os.RemoveAll(newVault)
		}
	}

	if err := promoteEmptyTarget(tmpVault, newVault); err != nil {
		return fmt.Errorf("deploy: activate migrated vault: %w", err)
	}
	vaultPromoted = true
	if err := promoteEmptyTarget(tmpBackups, newBackups); err != nil {
		rollbackPromotion()
		return fmt.Errorf("deploy: activate migrated backups: %w", err)
	}
	backupsPromoted = true
	cleanupTemps = false

	if _, err := e.cfgStore.Update(config.ConfigPatch{VaultRoot: &cleanedNew}); err != nil {
		rollbackPromotion()
		return err
	}

	_ = os.RemoveAll(oldVault)
	_ = os.RemoveAll(oldBackups)

	e.emit("storage:migrate", StorageMigrateProgress{
		Stage:       "done",
		FilesCopied: copiedFiles,
		TotalFiles:  totalFiles,
		BytesCopied: copiedBytes,
		TotalBytes:  totalBytes,
		Percent:     100,
	})
	return nil
}

// GetStorageStats computes byte totals for vault/, backups/, and reclaimable orphan entries.
func (e *Engine) GetStorageStats() (StorageStats, error) {
	releaseOp, err := e.tryAcquireOp()
	if err != nil {
		return StorageStats{}, err
	}
	defer releaseOp()
	cfg, err := e.cfgStore.Load()
	if err != nil {
		return StorageStats{}, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return StorageStats{}, err
	}
	vaultDir := e.cfgStore.VaultDir(cfg)
	backupsRoot := e.cfgStore.BackupsDir(cfg)
	scan, err := scanStorage(vaultDir, backupsRoot, st)
	if err != nil {
		return StorageStats{}, err
	}
	return StorageStats{
		VaultBytes:  scan.vaultBytes,
		BackupBytes: scan.backupBytes,
		OrphanBytes: scan.orphanBytes,
		VaultRoot:   filepath.Dir(vaultDir),
	}, nil
}

// ClearOrphanCache removes unreferenced vault version dirs, stray staging temp dirs, and
// unreferenced backup files, returning the number of bytes freed.
func (e *Engine) ClearOrphanCache() (int64, error) {
	releaseExcl, err := e.tryAcquireExclusive("clear cache")
	if err != nil {
		return 0, err
	}
	defer releaseExcl()

	cfg, err := e.cfgStore.Load()
	if err != nil {
		return 0, err
	}
	st, err := e.stateStore.Load()
	if err != nil {
		return 0, err
	}
	vaultDir := e.cfgStore.VaultDir(cfg)
	backupsRoot := e.cfgStore.BackupsDir(cfg)
	scan, err := scanStorage(vaultDir, backupsRoot, st)
	if err != nil {
		return 0, err
	}

	var freed int64
	for _, f := range scan.orphanFiles {
		if err := os.Remove(f.path); err == nil {
			freed += f.size
		}
		parentRoot := vaultDir
		if !isSubpathOrSame(f.path, vaultDir) {
			parentRoot = backupsRoot
		}
		pruneEmptyDirs(f.path, parentRoot)
	}
	for _, dir := range scan.emptyOrphanDirs {
		parentRoot := vaultDir
		if !isSubpathOrSame(dir, vaultDir) {
			parentRoot = backupsRoot
		}
		_ = os.Remove(dir)
		pruneEmptyDirs(dir, parentRoot)
	}
	return freed, nil
}

type orphanFile struct {
	path string
	size int64
}

type storageScan struct {
	vaultBytes      int64
	backupBytes     int64
	orphanBytes     int64
	orphanFiles     []orphanFile
	emptyOrphanDirs []string
}

func scanStorage(vaultDir, backupsRoot string, st *state.State) (storageScan, error) {
	activeVaultDirs := make(map[string]bool)
	activeBackupFiles := make(map[string]bool)
	for gameID, gs := range st.Games {
		if gs == nil {
			continue
		}
		for _, m := range gs.Mods {
			if m == nil {
				continue
			}
			activeVaultDirs[normPathKey(filepath.Join(vaultDir, gameID, m.ID, m.Version))] = true
		}
		for _, bak := range gs.Backups {
			activeBackupFiles[normPathKey(filepath.Join(backupsRoot, gameID, bak.BackupFile))] = true
		}
	}

	var scan storageScan
	if info, err := os.Stat(vaultDir); err == nil && info.IsDir() {
		err = filepath.WalkDir(vaultDir, func(path string, d fs.DirEntry, walkErr error) error {
			if walkErr != nil {
				return walkErr
			}
			if samePath(path, vaultDir) {
				return nil
			}
			rel, err := filepath.Rel(vaultDir, path)
			if err != nil {
				return err
			}
			parts := strings.Split(filepath.ToSlash(rel), "/")
			if d.IsDir() {
				if len(parts) == 3 {
					if !activeVaultDirs[normPathKey(path)] {
						entries, err := os.ReadDir(path)
						if err == nil && len(entries) == 0 {
							scan.emptyOrphanDirs = append(scan.emptyOrphanDirs, path)
						}
					}
				} else if len(parts) == 1 && strings.HasPrefix(parts[0], ".") {
					entries, err := os.ReadDir(path)
					if err == nil && len(entries) == 0 {
						scan.emptyOrphanDirs = append(scan.emptyOrphanDirs, path)
					}
				}
				return nil
			}
			finfo, err := d.Info()
			if err != nil {
				return err
			}
			sz := finfo.Size()
			scan.vaultBytes += sz
			isActive := false
			if len(parts) >= 4 {
				verDir := filepath.Join(vaultDir, parts[0], parts[1], parts[2])
				isActive = activeVaultDirs[normPathKey(verDir)]
			}
			if !isActive {
				scan.orphanBytes += sz
				scan.orphanFiles = append(scan.orphanFiles, orphanFile{path: path, size: sz})
			}
			return nil
		})
		if err != nil {
			return scan, fmt.Errorf("deploy: scan vault: %w", err)
		}
	}

	if info, err := os.Stat(backupsRoot); err == nil && info.IsDir() {
		err = filepath.WalkDir(backupsRoot, func(path string, d fs.DirEntry, walkErr error) error {
			if walkErr != nil {
				return walkErr
			}
			if samePath(path, backupsRoot) || d.IsDir() {
				return nil
			}
			finfo, err := d.Info()
			if err != nil {
				return err
			}
			sz := finfo.Size()
			scan.backupBytes += sz
			if !activeBackupFiles[normPathKey(path)] {
				scan.orphanBytes += sz
				scan.orphanFiles = append(scan.orphanFiles, orphanFile{path: path, size: sz})
			}
			return nil
		})
		if err != nil {
			return scan, fmt.Errorf("deploy: scan backups: %w", err)
		}
	}

	return scan, nil
}

type fileEntry struct {
	rel  string
	size int64
}

func collectFiles(root string) ([]fileEntry, int64, error) {
	info, err := os.Stat(root)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil, 0, nil
		}
		return nil, 0, err
	}
	if !info.IsDir() {
		return nil, 0, fmt.Errorf("deploy: %q is not a directory", root)
	}
	var entries []fileEntry
	var total int64
	err = filepath.WalkDir(root, func(path string, d fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if d.IsDir() {
			return nil
		}
		finfo, err := d.Info()
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(root, path)
		if err != nil {
			return err
		}
		entries = append(entries, fileEntry{rel: filepath.ToSlash(rel), size: finfo.Size()})
		total += finfo.Size()
		return nil
	})
	return entries, total, err
}

func isDirAbsentOrEmpty(dir string) (bool, error) {
	info, err := os.Stat(dir)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return true, nil
		}
		return false, err
	}
	if !info.IsDir() {
		return false, errs.New(errs.CodeValidation, fmt.Sprintf("Path %q is not a directory", dir))
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return false, err
	}
	return len(entries) == 0, nil
}

func promoteEmptyTarget(tmpDir, targetDir string) error {
	if _, err := os.Stat(targetDir); err == nil {
		if err := os.Remove(targetDir); err != nil {
			return err
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return os.Rename(tmpDir, targetDir)
}

func isSubpathOrSame(child, parent string) bool {
	cc := filepath.Clean(child)
	cp := filepath.Clean(parent)
	if runtime.GOOS == "windows" {
		cc = strings.ToLower(cc)
		cp = strings.ToLower(cp)
	}
	if cc == cp {
		return true
	}
	rel, err := filepath.Rel(cp, cc)
	return err == nil && rel != "." && !strings.HasPrefix(rel, "..")
}

func normPathKey(p string) string {
	cleaned := filepath.Clean(p)
	if runtime.GOOS == "windows" {
		return strings.ToLower(cleaned)
	}
	return cleaned
}
