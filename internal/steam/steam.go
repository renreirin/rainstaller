package steam

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/platform"
)

const defaultSteamRoot = `C:\Program Files (x86)\Steam`

// DetectResult describes the outcome of locating a game installation across Steam libraries.
type DetectResult struct {
	Path     string `json:"path"`
	Verified bool   `json:"verified"`
	Source   string `json:"source"` // "appmanifest" | "folder-fallback" | "none"
}

// Detector locates Steam library roots and game installations.
type Detector struct {
	steamRootFn func() (string, error)
}

// NewDetector creates a Detector using the provided Steam root resolver.
func NewDetector(steamRootFn func() (string, error)) *Detector {
	return &Detector{steamRootFn: steamRootFn}
}

// DefaultDetector creates a Detector backed by the OS Steam registry lookup,
// falling back to the standard Windows Steam install directory if unavailable.
func DefaultDetector() *Detector {
	return NewDetector(func() (string, error) {
		root, err := platform.ReadSteamRegistryPath()
		if err == nil && strings.TrimSpace(root) != "" {
			return root, nil
		}
		return defaultSteamRoot, nil
	})
}

// LibraryRoots returns all deduplicated Steam library root paths, always starting with the primary Steam root.
func (d *Detector) LibraryRoots() ([]string, error) {
	if d == nil || d.steamRootFn == nil {
		return nil, errors.New("steam: detector has no steam root resolver")
	}
	rawRoot, err := d.steamRootFn()
	if err != nil {
		return nil, fmt.Errorf("steam: resolve steam root: %w", err)
	}
	if strings.TrimSpace(rawRoot) == "" {
		return nil, errors.New("steam: empty steam root path")
	}

	steamRoot := cleanOSPath(rawRoot)
	roots := []string{steamRoot}
	seen := map[string]struct{}{pathDedupKey(steamRoot): {}}

	vdfPath := filepath.Join(steamRoot, "steamapps", "libraryfolders.vdf")
	f, err := os.Open(vdfPath)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return roots, nil
		}
		return nil, fmt.Errorf("steam: open libraryfolders.vdf: %w", err)
	}
	defer f.Close()

	rootNode, err := ParseVDF(f)
	if err != nil {
		return nil, fmt.Errorf("steam: parse libraryfolders.vdf: %w", err)
	}
	libNode, ok := rootNode.Get("libraryfolders")
	if !ok || libNode.Children == nil {
		return roots, nil
	}

	for _, key := range sortedLibraryKeys(libNode.Children) {
		entry := libNode.Children[key]
		if entry == nil {
			continue
		}
		var candidate string
		if pathNode, ok := entry.Get("path"); ok {
			candidate = pathNode.Value
		} else if isDigits(key) {
			candidate = entry.Value
		}
		if strings.TrimSpace(candidate) == "" {
			continue
		}
		cleaned := cleanOSPath(candidate)
		dk := pathDedupKey(cleaned)
		if _, exists := seen[dk]; exists {
			continue
		}
		seen[dk] = struct{}{}
		roots = append(roots, cleaned)
	}

	return roots, nil
}

// DetectGame searches all Steam libraries for the game using appmanifest_<appId>.acf first,
// then falls back to steamapps/common/<steamFolderName>.
func (d *Detector) DetectGame(detect catalog.GameDetect) (DetectResult, error) {
	roots, err := d.LibraryRoots()
	if err != nil {
		return DetectResult{Source: "none"}, err
	}

	if detect.SteamAppID > 0 {
		acfName := fmt.Sprintf("appmanifest_%d.acf", detect.SteamAppID)
		var unverifiedACF string
		for _, root := range roots {
			installDir := readAppManifestInstallDir(filepath.Join(root, "steamapps", acfName))
			if installDir == "" {
				continue
			}
			gameDir := filepath.Join(root, "steamapps", "common", filepath.FromSlash(installDir))
			if !isExistingDir(gameDir) {
				continue
			}
			if d.VerifyFolder(gameDir, detect.Executable) {
				return DetectResult{Path: gameDir, Verified: true, Source: "appmanifest"}, nil
			}
			if unverifiedACF == "" {
				unverifiedACF = gameDir
			}
		}
		if unverifiedACF != "" {
			return DetectResult{Path: unverifiedACF, Verified: false, Source: "appmanifest"}, nil
		}
	}

	if folderName := strings.TrimSpace(detect.SteamFolderName); folderName != "" {
		var unverifiedFallback string
		for _, root := range roots {
			gameDir := filepath.Join(root, "steamapps", "common", filepath.FromSlash(folderName))
			if !isExistingDir(gameDir) {
				continue
			}
			if d.VerifyFolder(gameDir, detect.Executable) {
				return DetectResult{Path: gameDir, Verified: true, Source: "folder-fallback"}, nil
			}
			if unverifiedFallback == "" {
				unverifiedFallback = gameDir
			}
		}
		if unverifiedFallback != "" {
			return DetectResult{Path: unverifiedFallback, Verified: false, Source: "folder-fallback"}, nil
		}
	}

	return DetectResult{Source: "none"}, nil
}

// VerifyFolder reports whether dir contains executable as an existing regular file.
func (d *Detector) VerifyFolder(dir, executable string) bool {
	if strings.TrimSpace(dir) == "" || strings.TrimSpace(executable) == "" {
		return false
	}
	exePath := filepath.Join(cleanOSPath(dir), filepath.FromSlash(strings.TrimSpace(executable)))
	info, err := os.Stat(exePath)
	return err == nil && info.Mode().IsRegular()
}

func readAppManifestInstallDir(acfPath string) string {
	f, err := os.Open(acfPath)
	if err != nil {
		return ""
	}
	defer f.Close()

	node, err := ParseVDF(f)
	if err != nil {
		return ""
	}
	installNode, ok := node.Get("AppState", "installdir")
	if !ok {
		return ""
	}
	return strings.TrimSpace(installNode.Value)
}

func isExistingDir(path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.IsDir()
}

func cleanOSPath(p string) string {
	return filepath.Clean(filepath.FromSlash(strings.TrimSpace(p)))
}

func pathDedupKey(p string) string {
	if runtime.GOOS == "windows" {
		return strings.ToLower(p)
	}
	return p
}

func isDigits(s string) bool {
	if s == "" {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

func sortedLibraryKeys(children map[string]*Node) []string {
	keys := make([]string, 0, len(children))
	for k := range children {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool {
		di, dj := isDigits(keys[i]), isDigits(keys[j])
		if di && dj {
			ni, ei := strconv.Atoi(keys[i])
			nj, ej := strconv.Atoi(keys[j])
			if ei == nil && ej == nil && ni != nj {
				return ni < nj
			}
		}
		if di != dj {
			return di
		}
		return keys[i] < keys[j]
	})
	return keys
}
