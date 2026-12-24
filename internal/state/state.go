package state

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
)

const SupportedSchemaVersion = 1

// State persists installed mod manifests, enabled flags, and backup indices across games.
type State struct {
	SchemaVersion int                   `json:"schemaVersion"`
	Games         map[string]*GameState `json:"games"`
}

// GameState tracks deployed files and original backups for a single game.
type GameState struct {
	DeployedRoot string                   `json:"deployedRoot,omitempty"`
	Mods         map[string]*InstalledMod `json:"mods"`
	Backups      map[string]BackupEntry   `json:"backups,omitempty"`
}

// InstalledMod records the staged version, dependency edges, and deployed file manifest for one mod.
type InstalledMod struct {
	ID          string         `json:"id"`
	GameID      string         `json:"gameId"`
	Name        string         `json:"name,omitempty"`
	Version     string         `json:"version"`
	Role        string         `json:"role,omitempty"`
	Enabled     bool           `json:"enabled"`
	Status      string         `json:"status,omitempty"` // "ok" | "drifted" | "missing-vault"
	Requires    []string       `json:"requires,omitempty"`
	InstalledAt string         `json:"installedAt,omitempty"`
	UpdatedAt   string         `json:"updatedAt,omitempty"`
	Files       []DeployedFile `json:"files"`
}

// DeployedFile records metadata for a single file managed by an installed mod.
type DeployedFile struct {
	RelPath            string `json:"relPath"`
	SHA256             string `json:"sha256"`
	Size               int64  `json:"size"`
	BackedUp           bool   `json:"backedUp"`
	Preserve           bool   `json:"preserve"`
	PreservedOnDisable bool   `json:"preservedOnDisable,omitempty"`
}

// BackupEntry maps a normalized relative game path to its original backup blob under backups/<gameId>/.
type BackupEntry struct {
	RelPath    string `json:"relPath"`
	BackupFile string `json:"backupFile"`
	SHA256     string `json:"sha256"`
	Size       int64  `json:"size"`
}

// NormalizePathKey returns a lowercase, forward-slash key for Windows case-insensitive lookups.
func NormalizePathKey(relPath string) string {
	return strings.ToLower(strings.ReplaceAll(strings.TrimSpace(relPath), `\`, "/"))
}

// BackupFilename returns the deterministic backup blob name (<sha256-of-normalized-relpath>.bak).
func BackupFilename(relPath string) string {
	sum := sha256.Sum256([]byte(NormalizePathKey(relPath)))
	return hex.EncodeToString(sum[:]) + ".bak"
}

// EnsureGame returns the GameState entry for gameID, creating and initializing it if absent.
func (s *State) EnsureGame(gameID string) *GameState {
	if s.Games == nil {
		s.Games = make(map[string]*GameState)
	}
	gs := s.Games[gameID]
	if gs == nil {
		gs = &GameState{
			Mods:    make(map[string]*InstalledMod),
			Backups: make(map[string]BackupEntry),
		}
		s.Games[gameID] = gs
		return gs
	}
	if gs.Mods == nil {
		gs.Mods = make(map[string]*InstalledMod)
	}
	if gs.Backups == nil {
		gs.Backups = make(map[string]BackupEntry)
	}
	return gs
}

// Store manages atomic persistence for state.json.
type Store struct {
	path string
	mu   sync.Mutex
}

// NewStore creates a Store backed by the file at path.
func NewStore(path string) *Store {
	return &Store{path: path}
}

func (st *Store) Path() string { return st.path }

// Load reads state.json, returning an empty initialized State if the file does not exist.
// Corrupt JSON returns an error without modifying the file on disk.
func (st *Store) Load() (*State, error) {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.loadLocked()
}

// Save validates and atomically writes s to state.json.
func (st *Store) Save(s *State) error {
	st.mu.Lock()
	defer st.mu.Unlock()
	return st.saveLocked(s)
}

// Update holds the store mutex across reload, mutation via fn, and atomic save
// so concurrent updates to different games cannot overwrite each other.
func (st *Store) Update(fn func(s *State) error) error {
	st.mu.Lock()
	defer st.mu.Unlock()

	s, err := st.loadLocked()
	if err != nil {
		return err
	}
	if err := fn(s); err != nil {
		return err
	}
	return st.saveLocked(s)
}

func (st *Store) loadLocked() (*State, error) {
	raw, err := os.ReadFile(st.path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return &State{
				SchemaVersion: SupportedSchemaVersion,
				Games:         make(map[string]*GameState),
			}, nil
		}
		return nil, fmt.Errorf("state: read %s: %w", st.path, err)
	}

	var s State
	if err := json.Unmarshal(raw, &s); err != nil {
		return nil, fmt.Errorf("state: parse %s: %w", st.path, err)
	}
	if err := normalizeState(&s); err != nil {
		return nil, err
	}
	return &s, nil
}

func (st *Store) saveLocked(s *State) error {
	if s == nil {
		return errors.New("state: cannot save nil state")
	}
	if err := normalizeState(s); err != nil {
		return err
	}

	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return fmt.Errorf("state: encode: %w", err)
	}
	return config.WriteFileAtomic(st.path, append(data, '\n'), 0o644)
}

func normalizeState(s *State) error {
	if s.SchemaVersion == 0 {
		s.SchemaVersion = SupportedSchemaVersion
	} else if s.SchemaVersion > SupportedSchemaVersion {
		return errs.New(
			errs.CodeSchemaUnsupported,
			"Please update Rainstaller to read this state file",
			map[string]any{
				"schemaVersion":    s.SchemaVersion,
				"supportedVersion": SupportedSchemaVersion,
			},
		)
	} else if s.SchemaVersion != SupportedSchemaVersion {
		return fmt.Errorf("state: unsupported schemaVersion %d", s.SchemaVersion)
	}

	if s.Games == nil {
		s.Games = make(map[string]*GameState)
	}
	for gameID, gs := range s.Games {
		if gs == nil {
			s.Games[gameID] = &GameState{
				Mods:    make(map[string]*InstalledMod),
				Backups: make(map[string]BackupEntry),
			}
			continue
		}
		if gs.Mods == nil {
			gs.Mods = make(map[string]*InstalledMod)
		}
		if gs.Backups == nil {
			gs.Backups = make(map[string]BackupEntry)
		}
	}
	return nil
}
