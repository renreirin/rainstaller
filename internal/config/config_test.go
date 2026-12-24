package config

import (
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

func TestConfigConstants(t *testing.T) {
	if AppVersion != "0.1.0" {
		t.Fatalf("AppVersion = %q, want %q", AppVersion, "0.1.0")
	}
	if UserAgent != "Rainstaller/0.1.0" {
		t.Fatalf("UserAgent = %q, want %q", UserAgent, "Rainstaller/0.1.0")
	}
	if DefaultCatalogURL != "https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json" {
		t.Fatalf("DefaultCatalogURL = %q, unexpected value", DefaultCatalogURL)
	}
}

func TestConfigDefaultsWhenMissing(t *testing.T) {
	store := NewStore(t.TempDir())
	cfg, err := store.Load()
	if err != nil {
		t.Fatalf("Load() unexpected error: %v", err)
	}
	if cfg.SchemaVersion != 1 {
		t.Fatalf("SchemaVersion = %d, want 1", cfg.SchemaVersion)
	}
	if cfg.Theme != "light" {
		t.Fatalf("Theme = %q, want %q", cfg.Theme, "light")
	}
	if cfg.CatalogURL != DefaultCatalogURL {
		t.Fatalf("CatalogURL = %q, want %q", cfg.CatalogURL, DefaultCatalogURL)
	}
	if cfg.VaultRoot != "" {
		t.Fatalf("VaultRoot = %q, want empty", cfg.VaultRoot)
	}
	if cfg.GameFolders == nil || len(cfg.GameFolders) != 0 {
		t.Fatalf("GameFolders = %#v, want non-nil empty map", cfg.GameFolders)
	}
}

func TestConfigSaveLoadAndUpdateAtomic(t *testing.T) {
	baseDir := t.TempDir()
	store := NewStore(baseDir)

	theme := "dark"
	updated, err := store.Update(ConfigPatch{
		Theme:       &theme,
		GameFolders: map[string]string{"gtfo": `D:\Games\GTFO`},
	})
	if err != nil {
		t.Fatalf("Update() unexpected error: %v", err)
	}
	if updated.Theme != "dark" {
		t.Fatalf("Theme = %q, want %q", updated.Theme, "dark")
	}
	if updated.GameFolders["gtfo"] != `D:\Games\GTFO` {
		t.Fatalf("GameFolders[gtfo] = %q, want %q", updated.GameFolders["gtfo"], `D:\Games\GTFO`)
	}

	reloaded, err := store.Load()
	if err != nil {
		t.Fatalf("Load() after Update() error: %v", err)
	}
	if !reflect.DeepEqual(reloaded, updated) {
		t.Fatalf("reloaded = %#v, want %#v", reloaded, updated)
	}

	if got, want := store.VaultDir(reloaded), filepath.Join(baseDir, "vault"); got != want {
		t.Fatalf("VaultDir = %q, want %q", got, want)
	}
	if got, want := store.BackupsDir(reloaded), filepath.Join(baseDir, "backups"); got != want {
		t.Fatalf("BackupsDir = %q, want %q", got, want)
	}

	customRoot := filepath.Join(t.TempDir(), "custom-storage")
	updated, err = store.Update(ConfigPatch{
		VaultRoot:   &customRoot,
		GameFolders: map[string]string{"lethal": `C:\Steam\Lethal Company`},
	})
	if err != nil {
		t.Fatalf("second Update() error: %v", err)
	}
	if updated.GameFolders["gtfo"] != `D:\Games\GTFO` || updated.GameFolders["lethal"] != `C:\Steam\Lethal Company` {
		t.Fatalf("GameFolders merge failed: %#v", updated.GameFolders)
	}
	if got, want := store.VaultDir(updated), filepath.Join(customRoot, "vault"); got != want {
		t.Fatalf("custom VaultDir = %q, want %q", got, want)
	}
	if got, want := store.BackupsDir(updated), filepath.Join(customRoot, "backups"); got != want {
		t.Fatalf("custom BackupsDir = %q, want %q", got, want)
	}
	if got, want := store.ConfigPath(), filepath.Join(baseDir, "config.json"); got != want {
		t.Fatalf("ConfigPath = %q, want %q", got, want)
	}
	if got, want := store.CatalogCachePath(), filepath.Join(baseDir, "catalog-cache.json"); got != want {
		t.Fatalf("CatalogCachePath = %q, want %q", got, want)
	}
	if got, want := store.StatePath(), filepath.Join(baseDir, "state.json"); got != want {
		t.Fatalf("StatePath = %q, want %q", got, want)
	}
	if defStore, err := DefaultStore(); err != nil {
		t.Fatalf("DefaultStore() error: %v", err)
	} else if !strings.HasSuffix(defStore.ConfigPath(), filepath.Join("Rainstaller", "config.json")) {
		t.Fatalf("DefaultStore ConfigPath = %q, expected Rainstaller/config.json suffix", defStore.ConfigPath())
	}

	entries, err := os.ReadDir(baseDir)
	if err != nil {
		t.Fatalf("ReadDir(baseDir) error: %v", err)
	}
	for _, entry := range entries {
		if strings.HasSuffix(entry.Name(), ".tmp") {
			t.Fatalf("found leftover temp file %q in baseDir", entry.Name())
		}
	}
}

func TestConfigCorruptJSONReturnsErrorWithoutOverwriting(t *testing.T) {
	dir := t.TempDir()
	store := NewStore(dir)
	if err := os.WriteFile(store.ConfigPath(), []byte("{broken"), 0o644); err != nil {
		t.Fatalf("seed corrupt config: %v", err)
	}

	if _, err := store.Load(); err == nil {
		t.Fatal("Load() expected error on corrupt JSON, got nil")
	}

	theme := "dark"
	if _, err := store.Update(ConfigPatch{Theme: &theme}); err == nil {
		t.Fatal("Update() expected error on corrupt JSON, got nil")
	}

	raw, err := os.ReadFile(store.ConfigPath())
	if err != nil {
		t.Fatalf("ReadFile after failed Load/Update: %v", err)
	}
	if string(raw) != "{broken" {
		t.Fatalf("corrupt file was modified: got %q, want %q", string(raw), "{broken")
	}
}

func TestConfigRejectsInvalidTheme(t *testing.T) {
	store := NewStore(t.TempDir())
	bad := "neon"
	if _, err := store.Update(ConfigPatch{Theme: &bad}); err == nil {
		t.Fatal("Update() expected error for invalid theme, got nil")
	}

	for _, valid := range []string{"system", "light", "dark"} {
		v := valid
		cfg, err := store.Update(ConfigPatch{Theme: &v})
		if err != nil {
			t.Fatalf("Update(theme=%q) unexpected error: %v", valid, err)
		}
		if cfg.Theme != valid {
			t.Fatalf("cfg.Theme = %q, want %q", cfg.Theme, valid)
		}
	}
}

func TestWriteFileAtomicCreatesNestedDirAndReplaces(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "nested", "dir")
	target := filepath.Join(dir, "data.json")

	if err := WriteFileAtomic(target, []byte("first"), 0o644); err != nil {
		t.Fatalf("first WriteFileAtomic error: %v", err)
	}
	if err := WriteFileAtomic(target, []byte("second"), 0o644); err != nil {
		t.Fatalf("second WriteFileAtomic error: %v", err)
	}

	got, err := os.ReadFile(target)
	if err != nil {
		t.Fatalf("ReadFile error: %v", err)
	}
	if string(got) != "second" {
		t.Fatalf("file content = %q, want %q", string(got), "second")
	}

	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatalf("ReadDir error: %v", err)
	}
	if len(entries) != 1 || entries[0].Name() != "data.json" {
		t.Fatalf("unexpected files in dir: %v", entries)
	}
}
