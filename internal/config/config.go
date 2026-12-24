package config

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
)

const (
	AppVersion        = "0.1.0"
	UserAgent         = "Rainstaller/" + AppVersion
	DefaultCatalogURL = "https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json"
)

// Config holds persisted Rainstaller application settings.
type Config struct {
	SchemaVersion int               `json:"schemaVersion"`
	Theme         string            `json:"theme"`
	CatalogURL    string            `json:"catalogUrl"`
	VaultRoot     string            `json:"vaultRoot"`
	GameFolders   map[string]string `json:"gameFolders"`
}

// ConfigPatch describes partial updates to Config.
type ConfigPatch struct {
	Theme       *string           `json:"theme,omitempty"`
	CatalogURL  *string           `json:"catalogUrl,omitempty"`
	VaultRoot   *string           `json:"vaultRoot,omitempty"`
	GameFolders map[string]string `json:"gameFolders,omitempty"`
}

// Store manages atomic persistence for config.json and resolves AppData paths.
type Store struct {
	baseDir string
	mu      sync.Mutex
}

// NewStore creates a Store rooted at baseDir.
func NewStore(baseDir string) *Store {
	return &Store{baseDir: baseDir}
}

// DefaultStore creates a Store rooted at the OS user config directory under Rainstaller.
func DefaultStore() (*Store, error) {
	dir, err := os.UserConfigDir()
	if err != nil {
		return nil, fmt.Errorf("config: resolve user config dir: %w", err)
	}
	return NewStore(filepath.Join(dir, "Rainstaller")), nil
}

func (s *Store) ConfigPath() string       { return filepath.Join(s.baseDir, "config.json") }
func (s *Store) CatalogCachePath() string { return filepath.Join(s.baseDir, "catalog-cache.json") }
func (s *Store) StatePath() string        { return filepath.Join(s.baseDir, "state.json") }

func (s *Store) VaultDir(cfg Config) string {
	return filepath.Join(s.storageRoot(cfg), "vault")
}

func (s *Store) BackupsDir(cfg Config) string {
	return filepath.Join(s.storageRoot(cfg), "backups")
}

func (s *Store) storageRoot(cfg Config) string {
	if root := strings.TrimSpace(cfg.VaultRoot); root != "" {
		return root
	}
	return s.baseDir
}

// Load reads config.json, returning defaults if the file does not exist.
// Corrupt JSON returns an error without modifying the file on disk.
func (s *Store) Load() (Config, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.loadLocked()
}

// Save validates and atomically writes cfg to config.json.
func (s *Store) Save(cfg Config) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.saveLocked(cfg)
}

// Update loads the current config, applies non-nil patch fields, and atomically saves it.
func (s *Store) Update(patch ConfigPatch) (Config, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	cfg, err := s.loadLocked()
	if err != nil {
		return Config{}, err
	}
	if patch.Theme != nil {
		cfg.Theme = *patch.Theme
	}
	if patch.CatalogURL != nil {
		cfg.CatalogURL = *patch.CatalogURL
	}
	if patch.VaultRoot != nil {
		cfg.VaultRoot = strings.TrimSpace(*patch.VaultRoot)
	}
	for gameID, folder := range patch.GameFolders {
		if strings.TrimSpace(folder) == "" {
			delete(cfg.GameFolders, gameID)
		} else {
			cfg.GameFolders[gameID] = folder
		}
	}

	if err := s.saveLocked(cfg); err != nil {
		return Config{}, err
	}
	return cfg, nil
}

func (s *Store) loadLocked() (Config, error) {
	raw, err := os.ReadFile(s.ConfigPath())
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return defaultConfig(), nil
		}
		return Config{}, fmt.Errorf("config: read %s: %w", s.ConfigPath(), err)
	}

	var cfg Config
	if err := json.Unmarshal(raw, &cfg); err != nil {
		return Config{}, fmt.Errorf("config: parse %s: %w", s.ConfigPath(), err)
	}
	if cfg.SchemaVersion == 0 {
		cfg.SchemaVersion = 1
	} else if cfg.SchemaVersion != 1 {
		return Config{}, fmt.Errorf("config: unsupported schemaVersion %d", cfg.SchemaVersion)
	}
	if cfg.Theme == "" {
		cfg.Theme = "light"
	}
	if !isValidTheme(cfg.Theme) {
		return Config{}, fmt.Errorf("config: invalid theme %q", cfg.Theme)
	}
	if strings.TrimSpace(cfg.CatalogURL) == "" {
		cfg.CatalogURL = DefaultCatalogURL
	}
	if cfg.GameFolders == nil {
		cfg.GameFolders = map[string]string{}
	}
	return cfg, nil
}

func (s *Store) saveLocked(cfg Config) error {
	if cfg.SchemaVersion == 0 {
		cfg.SchemaVersion = 1
	} else if cfg.SchemaVersion != 1 {
		return fmt.Errorf("config: unsupported schemaVersion %d", cfg.SchemaVersion)
	}
	if !isValidTheme(cfg.Theme) {
		return fmt.Errorf("config: invalid theme %q (want system, light, or dark)", cfg.Theme)
	}
	if strings.TrimSpace(cfg.CatalogURL) == "" {
		cfg.CatalogURL = DefaultCatalogURL
	}
	if cfg.GameFolders == nil {
		cfg.GameFolders = map[string]string{}
	}

	data, err := json.MarshalIndent(cfg, "", "  ")
	if err != nil {
		return fmt.Errorf("config: encode: %w", err)
	}
	return WriteFileAtomic(s.ConfigPath(), append(data, '\n'), 0o644)
}

func defaultConfig() Config {
	return Config{
		SchemaVersion: 1,
		Theme:         "light",
		CatalogURL:    DefaultCatalogURL,
		VaultRoot:     "",
		GameFolders:   map[string]string{},
	}
}

func isValidTheme(theme string) bool {
	return theme == "system" || theme == "light" || theme == "dark"
}
