package state

import (
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"sync"
	"testing"
)

func TestLoadMissingStateReturnsEmptyInitializedState(t *testing.T) {
	store := NewStore(filepath.Join(t.TempDir(), "state.json"))

	st, err := store.Load()
	if err != nil {
		t.Fatalf("Load() unexpected error: %v", err)
	}
	if st.SchemaVersion != SupportedSchemaVersion {
		t.Fatalf("SchemaVersion = %d, want %d", st.SchemaVersion, SupportedSchemaVersion)
	}
	if st.Games == nil {
		t.Fatal("Games map must be initialized, got nil")
	}
	if len(st.Games) != 0 {
		t.Fatalf("Games len = %d, want 0", len(st.Games))
	}
}

func TestSaveAndLoadRoundTripAtomic(t *testing.T) {
	path := filepath.Join(t.TempDir(), "nested", "state.json")
	store := NewStore(path)

	want := &State{
		SchemaVersion: 1,
		Games: map[string]*GameState{
			"ror2": {
				DeployedRoot: `D:\SteamLibrary\steamapps\common\Risk of Rain 2`,
				Mods: map[string]*InstalledMod{
					"bepinex": {
						ID:          "bepinex",
						GameID:      "ror2",
						Name:        "BepInExPack",
						Version:     "5.4.2117",
						Role:        "framework",
						Enabled:     true,
						Status:      "ok",
						Requires:    []string{"dep-a"},
						InstalledAt: "2026-12-24T00:00:00Z",
						Files: []DeployedFile{
							{
								RelPath:  "winhttp.dll",
								SHA256:   "abc123",
								Size:     42,
								BackedUp: true,
								Preserve: false,
							},
						},
					},
				},
				Backups: map[string]BackupEntry{
					NormalizePathKey("winhttp.dll"): {
						RelPath:    "winhttp.dll",
						BackupFile: BackupFilename("winhttp.dll"),
						SHA256:     "orig456",
						Size:       99,
					},
				},
			},
		},
	}

	if err := store.Save(want); err != nil {
		t.Fatalf("Save() unexpected error: %v", err)
	}

	got, err := store.Load()
	if err != nil {
		t.Fatalf("Load() unexpected error: %v", err)
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("round-trip mismatch:\ngot:  %+v\nwant: %+v", got, want)
	}

	// Ensure no leftover temp files remain beside state.json.
	entries, err := os.ReadDir(filepath.Dir(path))
	if err != nil {
		t.Fatalf("ReadDir() error: %v", err)
	}
	if len(entries) != 1 || entries[0].Name() != "state.json" {
		t.Fatalf("unexpected directory contents after atomic save: %v", entries)
	}
}

func TestLoadCorruptStateReturnsErrorWithoutWipingFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.json")
	const corrupt = "{not valid json"
	if err := os.WriteFile(path, []byte(corrupt), 0o644); err != nil {
		t.Fatalf("write corrupt file: %v", err)
	}

	store := NewStore(path)
	if _, err := store.Load(); err == nil {
		t.Fatal("Load() expected error for corrupt JSON, got nil")
	}

	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("ReadFile() after failed Load: %v", err)
	}
	if string(raw) != corrupt {
		t.Fatalf("corrupt state.json was modified: got %q, want %q", string(raw), corrupt)
	}
}

func TestNormalizePathKeyAndBackupFilenameCaseInsensitive(t *testing.T) {
	k1 := NormalizePathKey("BepInEx/Config/A.cfg")
	k2 := NormalizePathKey(`bepinex\config\a.cfg`)
	if k1 != "bepinex/config/a.cfg" {
		t.Fatalf("NormalizePathKey = %q, want %q", k1, "bepinex/config/a.cfg")
	}
	if k1 != k2 {
		t.Fatalf("keys differ: %q vs %q", k1, k2)
	}

	b1 := BackupFilename("BepInEx/Config/A.cfg")
	b2 := BackupFilename(`bepinex\config\a.cfg`)
	if b1 != b2 {
		t.Fatalf("BackupFilename mismatch: %q vs %q", b1, b2)
	}
	if filepath.Ext(b1) != ".bak" || len(b1) != 64+4 {
		t.Fatalf("unexpected BackupFilename format: %q", b1)
	}
}

func TestStateStoreConcurrentUpdatesPreserveAllGames(t *testing.T) {
	store := NewStore(filepath.Join(t.TempDir(), "state.json"))
	const numGames = 16

	var wg sync.WaitGroup
	errs := make(chan error, numGames)
	for i := 0; i < numGames; i++ {
		gameID := fmt.Sprintf("game-%d", i)
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			if err := store.Update(func(s *State) error {
				gs := s.EnsureGame(id)
				gs.DeployedRoot = filepath.Join(`C:\Games`, id)
				gs.Mods["mod-"+id] = &InstalledMod{
					ID:      "mod-" + id,
					GameID:  id,
					Version: "1.0.0",
					Enabled: true,
					Files:   []DeployedFile{{RelPath: "a.dll", SHA256: "abc", Size: 3}},
				}
				return nil
			}); err != nil {
				errs <- err
			}
		}(gameID)
	}
	wg.Wait()
	close(errs)

	for err := range errs {
		t.Fatalf("concurrent Update() error: %v", err)
	}

	got, err := store.Load()
	if err != nil {
		t.Fatalf("Load() error: %v", err)
	}
	if len(got.Games) != numGames {
		t.Fatalf("got %d games after concurrent updates, want %d", len(got.Games), numGames)
	}
	for i := 0; i < numGames; i++ {
		id := fmt.Sprintf("game-%d", i)
		if gs := got.Games[id]; gs == nil || gs.Mods["mod-"+id] == nil {
			t.Fatalf("game %q missing after concurrent updates: %+v", id, gs)
		}
	}
}
