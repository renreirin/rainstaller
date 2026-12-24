package vault

import (
	"archive/zip"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/errs"
)

const (
	DefaultMaxFiles     = 5000
	DefaultMaxFileSize  = int64(512 << 20) // 512 MiB
	DefaultMaxTotalSize = int64(2 << 30)   // 2 GiB

	builtInPreserveGlob = "BepInEx/config/**"
)

var defaultRootMetadata = map[string]struct{}{
	"manifest.json": {},
	"icon.png":      {},
	"readme.md":     {},
	"changelog.md":  {},
	"license":       {},
	"license.md":    {},
	"license.txt":   {},
}

// ExtractLimits bounds archive and file staging against zip bombs and excessive file counts.
type ExtractLimits struct {
	MaxFiles     int
	MaxFileSize  int64
	MaxTotalSize int64
}

// StagedFile describes one file written into an immutable mod version directory in the vault.
type StagedFile struct {
	RelPath  string `json:"relPath"`
	SHA256   string `json:"sha256"`
	Size     int64  `json:"size"`
	Preserve bool   `json:"preserve"`
}

// Vault stores immutable extracted mod versions under <rootDir>/<gameID>/<modID>/<version>.
type Vault struct {
	rootDir string
	limits  ExtractLimits
}

// New constructs a Vault rooted at rootDir, filling non-positive limits with safe defaults.
func New(rootDir string, limits ExtractLimits) *Vault {
	if limits.MaxFiles <= 0 {
		limits.MaxFiles = DefaultMaxFiles
	}
	if limits.MaxFileSize <= 0 {
		limits.MaxFileSize = DefaultMaxFileSize
	}
	if limits.MaxTotalSize <= 0 {
		limits.MaxTotalSize = DefaultMaxTotalSize
	}
	return &Vault{
		rootDir: rootDir,
		limits:  limits,
	}
}

func (v *Vault) Root() string { return v.rootDir }

func (v *Vault) ModDir(gameID, modID string) string {
	return filepath.Join(v.rootDir, gameID, modID)
}

func (v *Vault) ModVersionDir(gameID, modID, version string) string {
	return filepath.Join(v.rootDir, gameID, modID, version)
}

// StageFile stages a single downloaded file into the immutable vault version directory.
func (v *Vault) StageFile(
	gameID, modID, version, srcFile string,
	install catalog.ModInstall,
	defaultFilename string,
) ([]StagedFile, error) {
	if err := validateVersionIDs(gameID, modID, version); err != nil {
		return nil, err
	}

	fi, err := os.Lstat(srcFile)
	if err != nil {
		return nil, fmt.Errorf("vault: stat %s: %w", srcFile, err)
	}
	if fi.Mode()&os.ModeSymlink != 0 {
		return nil, errs.New(errs.CodeValidation, fmt.Sprintf("Source file %q must not be a symlink", srcFile))
	}
	if !fi.Mode().IsRegular() {
		return nil, errs.New(errs.CodeValidation, fmt.Sprintf("Source file %q must be a regular file", srcFile))
	}

	filename := strings.TrimSpace(install.TargetName)
	if filename == "" {
		filename = strings.TrimSpace(defaultFilename)
	}
	if filename == "" {
		filename = filepath.Base(srcFile)
	}
	normName, err := NormalizeRelPath(filename)
	if err != nil {
		return nil, err
	}

	targetDir, err := normalizeOptionalDir(install.TargetDir)
	if err != nil {
		return nil, err
	}
	relPath := normName
	if targetDir != "" {
		relPath = targetDir + "/" + normName
	}
	relPath, err = NormalizeRelPath(relPath)
	if err != nil {
		return nil, err
	}

	stagingDir, cleanup, err := v.createStagingDir(gameID, modID)
	if err != nil {
		return nil, err
	}
	keep := false
	defer func() {
		if !keep {
			cleanup()
		}
	}()

	src, err := os.Open(srcFile)
	if err != nil {
		return nil, fmt.Errorf("vault: open %s: %w", srcFile, err)
	}
	defer src.Close()

	size, sum, err := writeStagedFile(stagingDir, relPath, src, v.limits.MaxFileSize, v.limits.MaxTotalSize, 0)
	if err != nil {
		return nil, err
	}

	if err := replaceDirAtomic(stagingDir, v.ModVersionDir(gameID, modID, version)); err != nil {
		return nil, err
	}
	keep = true

	return []StagedFile{{
		RelPath:  relPath,
		SHA256:   sum,
		Size:     size,
		Preserve: shouldPreserve(relPath, install.PreservePaths),
	}}, nil
}

// StageArchive safely extracts a zip archive into the immutable vault version directory,
// validating all entries for traversal/symlinks before applying stripPrefix filter mode
// and enforcing file count, per-file, and total byte caps on actual decompressed streams.
func (v *Vault) StageArchive(
	gameID, modID, version, zipPath string,
	install catalog.ModInstall,
) ([]StagedFile, error) {
	if err := validateVersionIDs(gameID, modID, version); err != nil {
		return nil, err
	}

	stripPrefix, err := normalizeOptionalDir(install.StripPrefix)
	if err != nil {
		return nil, err
	}
	targetDir, err := normalizeOptionalDir(install.TargetDir)
	if err != nil {
		return nil, err
	}

	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		return nil, errs.New(errs.CodeValidation, fmt.Sprintf("Open archive %q: %v", filepath.Base(zipPath), err))
	}
	defer zr.Close()

	stagingDir, cleanup, err := v.createStagingDir(gameID, modID)
	if err != nil {
		return nil, err
	}
	keep := false
	defer func() {
		if !keep {
			cleanup()
		}
	}()

	var (
		staged     []StagedFile
		seen       = make(map[string]struct{})
		totalBytes int64
	)

	for _, f := range zr.File {
		mode := f.Mode()
		if mode&os.ModeSymlink != 0 {
			return nil, errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Archive contains forbidden symlink entry %q", f.Name),
				map[string]any{"entry": f.Name},
			)
		}

		rawSlash := strings.ReplaceAll(f.Name, `\`, "/")
		isDir := f.FileInfo().IsDir() || strings.HasSuffix(rawSlash, "/")
		if isDir {
			trimmed := strings.TrimSuffix(rawSlash, "/")
			if trimmed == "" || trimmed == "." {
				continue
			}
			if _, err := NormalizeRelPath(trimmed); err != nil {
				return nil, err
			}
			continue
		}
		if !mode.IsRegular() {
			return nil, errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Archive contains non-regular entry %q", f.Name),
				map[string]any{"entry": f.Name},
			)
		}

		entryPath, err := NormalizeRelPath(f.Name)
		if err != nil {
			return nil, err
		}

		// Apply stripPrefix in filter mode: skip entries outside <stripPrefix>/.
		if stripPrefix != "" {
			prefixWithSlash := stripPrefix + "/"
			if len(entryPath) <= len(prefixWithSlash) || !strings.EqualFold(entryPath[:len(prefixWithSlash)], prefixWithSlash) {
				continue
			}
			entryPath = entryPath[len(prefixWithSlash):]
		}

		if _, ignored := defaultRootMetadata[strings.ToLower(entryPath)]; ignored {
			continue
		}

		relPath := entryPath
		if targetDir != "" {
			relPath = targetDir + "/" + entryPath
		}
		relPath, err = NormalizeRelPath(relPath)
		if err != nil {
			return nil, err
		}

		if shouldExclude(entryPath, install.Exclude) || (relPath != entryPath && shouldExclude(relPath, install.Exclude)) {
			continue
		}

		key := strings.ToLower(relPath)
		if _, dup := seen[key]; dup {
			return nil, errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Archive contains duplicate case-insensitive path %q", relPath),
				map[string]any{"path": relPath},
			)
		}
		seen[key] = struct{}{}

		if len(staged)+1 > v.limits.MaxFiles {
			return nil, errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Archive exceeds maximum file count (%d)", v.limits.MaxFiles),
				map[string]any{"maxFiles": v.limits.MaxFiles},
			)
		}

		rc, err := f.Open()
		if err != nil {
			return nil, fmt.Errorf("vault: open zip entry %q: %w", f.Name, err)
		}
		size, sum, writeErr := writeStagedFile(stagingDir, relPath, rc, v.limits.MaxFileSize, v.limits.MaxTotalSize, totalBytes)
		closeErr := rc.Close()
		if writeErr != nil {
			if _, ok := errs.As(writeErr); ok {
				return nil, writeErr
			}
			if errors.Is(writeErr, zip.ErrFormat) || errors.Is(writeErr, zip.ErrChecksum) ||
				errors.Is(writeErr, zip.ErrAlgorithm) || errors.Is(writeErr, io.ErrUnexpectedEOF) {
				return nil, errs.New(
					errs.CodeValidation,
					fmt.Sprintf("Invalid archive entry %q: %v", f.Name, writeErr),
					map[string]any{"entry": f.Name},
				)
			}
			return nil, writeErr
		}
		if closeErr != nil {
			return nil, fmt.Errorf("vault: close zip entry %q: %w", f.Name, closeErr)
		}

		totalBytes += size
		staged = append(staged, StagedFile{
			RelPath:  relPath,
			SHA256:   sum,
			Size:     size,
			Preserve: shouldPreserve(relPath, install.PreservePaths),
		})
	}

	if len(staged) == 0 {
		return nil, errs.New(errs.CodeValidation, "Archive yielded no files to stage")
	}

	sort.Slice(staged, func(i, j int) bool {
		return staged[i].RelPath < staged[j].RelPath
	})

	if err := replaceDirAtomic(stagingDir, v.ModVersionDir(gameID, modID, version)); err != nil {
		return nil, err
	}
	keep = true
	return staged, nil
}

// RemoveVersion deletes a single staged version directory from the vault.
func (v *Vault) RemoveVersion(gameID, modID, version string) error {
	if err := validateVersionIDs(gameID, modID, version); err != nil {
		return err
	}
	return os.RemoveAll(v.ModVersionDir(gameID, modID, version))
}

// RemoveMod deletes all staged versions for a mod from the vault.
func (v *Vault) RemoveMod(gameID, modID string) error {
	if err := validateSegment(gameID, "gameId"); err != nil {
		return err
	}
	if err := validateSegment(modID, "modId"); err != nil {
		return err
	}
	return os.RemoveAll(v.ModDir(gameID, modID))
}

func (v *Vault) createStagingDir(gameID, modID string) (string, func(), error) {
	modDir := v.ModDir(gameID, modID)
	if err := os.MkdirAll(modDir, 0o755); err != nil {
		return "", nil, fmt.Errorf("vault: create mod dir: %w", err)
	}
	stagingDir, err := os.MkdirTemp(modDir, ".staging-*")
	if err != nil {
		return "", nil, fmt.Errorf("vault: create staging dir: %w", err)
	}
	return stagingDir, func() { _ = os.RemoveAll(stagingDir) }, nil
}

func writeStagedFile(
	stagingDir, relPath string,
	src io.Reader,
	maxFileSize, maxTotalSize, currentTotal int64,
) (int64, string, error) {
	maxRead := maxFileSize
	remaining := maxTotalSize - currentTotal
	if remaining < 0 {
		remaining = 0
	}
	if remaining < maxRead {
		maxRead = remaining
	}

	dstPath := filepath.Join(stagingDir, filepath.FromSlash(relPath))
	if err := os.MkdirAll(filepath.Dir(dstPath), 0o755); err != nil {
		return 0, "", fmt.Errorf("vault: create dir for %q: %w", relPath, err)
	}

	out, err := os.OpenFile(dstPath, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		return 0, "", fmt.Errorf("vault: create %q: %w", relPath, err)
	}

	hasher := sha256.New()
	limited := io.LimitReader(src, maxRead+1)
	n, copyErr := io.Copy(io.MultiWriter(out, hasher), limited)
	closeErr := out.Close()
	if copyErr != nil {
		return 0, "", fmt.Errorf("vault: write %q: %w", relPath, copyErr)
	}
	if closeErr != nil {
		return 0, "", fmt.Errorf("vault: close %q: %w", relPath, closeErr)
	}
	if n > maxRead {
		if n > maxFileSize {
			return 0, "", errs.New(
				errs.CodeValidation,
				fmt.Sprintf("File %q exceeds maximum file size (%d bytes)", relPath, maxFileSize),
				map[string]any{"path": relPath, "maxFileSize": maxFileSize},
			)
		}
		return 0, "", errs.New(
			errs.CodeValidation,
			fmt.Sprintf("Archive exceeds maximum total size (%d bytes)", maxTotalSize),
			map[string]any{"path": relPath, "maxTotalSize": maxTotalSize},
		)
	}
	return n, hex.EncodeToString(hasher.Sum(nil)), nil
}

func replaceDirAtomic(stagingDir, targetDir string) error {
	if _, err := os.Stat(targetDir); errors.Is(err, os.ErrNotExist) {
		return os.Rename(stagingDir, targetDir)
	} else if err != nil {
		return fmt.Errorf("vault: stat target dir: %w", err)
	}

	var rnd [8]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return fmt.Errorf("vault: random suffix: %w", err)
	}
	backupDir := filepath.Join(filepath.Dir(targetDir), ".replacing-"+hex.EncodeToString(rnd[:]))
	if err := os.Rename(targetDir, backupDir); err != nil {
		return fmt.Errorf("vault: move existing version aside: %w", err)
	}
	if err := os.Rename(stagingDir, targetDir); err != nil {
		_ = os.Rename(backupDir, targetDir)
		return fmt.Errorf("vault: promote staged version: %w", err)
	}
	_ = os.RemoveAll(backupDir)
	return nil
}

func shouldPreserve(relPath string, preservePaths []string) bool {
	if MatchGlob(builtInPreserveGlob, relPath) {
		return true
	}
	for _, pat := range preservePaths {
		if MatchGlob(pat, relPath) {
			return true
		}
	}
	return false
}

func shouldExclude(relPath string, exclude []string) bool {
	for _, pat := range exclude {
		if MatchGlob(pat, relPath) {
			return true
		}
	}
	return false
}

func normalizeOptionalDir(p string) (string, error) {
	trimmed := strings.TrimSpace(p)
	if trimmed == "" || trimmed == "." {
		return "", nil
	}
	trimmed = strings.TrimRight(trimmed, `/\`)
	if trimmed == "" {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Absolute path %q is not allowed", p))
	}
	return NormalizeRelPath(trimmed)
}

func validateVersionIDs(gameID, modID, version string) error {
	if err := validateSegment(gameID, "gameId"); err != nil {
		return err
	}
	if err := validateSegment(modID, "modId"); err != nil {
		return err
	}
	return validateSegment(version, "version")
}

func validateSegment(val, label string) error {
	if strings.TrimSpace(val) == "" ||
		strings.ContainsAny(val, "/\\:\x00") ||
		val == "." || val == ".." {
		return errs.New(errs.CodeValidation, fmt.Sprintf("Invalid %s %q", label, val))
	}
	return nil
}
