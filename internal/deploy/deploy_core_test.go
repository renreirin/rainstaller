package deploy

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
	"github.com/renreirin/Rainstaller/internal/steam"
)

type testEnv struct {
	t          *testing.T
	appDataDir string
	gameDir    string
	gameID     string
	exeName    string
	cfgStore   *config.Store
	stateStore *state.Store
	server     *httptest.Server
	mu         sync.Mutex
	artifacts  map[string][]byte
	downloads  map[string]int
	eventsMu   sync.Mutex
	events     []string
	engine     *Engine
}

func newTestEnv(t *testing.T) *testEnv {
	t.Helper()
	root := t.TempDir()
	appDataDir := filepath.Join(root, "appdata")
	gameDir := filepath.Join(root, "game")
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatalf("mkdir gameDir: %v", err)
	}
	exeName := "Game.exe"
	if err := os.WriteFile(filepath.Join(gameDir, exeName), []byte("exe"), 0o644); err != nil {
		t.Fatalf("write exe: %v", err)
	}

	gameID := "testgame"
	cfgStore := config.NewStore(appDataDir)
	if err := cfgStore.Save(config.Config{
		SchemaVersion: 1,
		Theme:         "light",
		CatalogURL:    config.DefaultCatalogURL,
		GameFolders:   map[string]string{gameID: gameDir},
	}); err != nil {
		t.Fatalf("save config: %v", err)
	}
	stateStore := state.NewStore(cfgStore.StatePath())

	env := &testEnv{
		t:          t,
		appDataDir: appDataDir,
		gameDir:    gameDir,
		gameID:     gameID,
		exeName:    exeName,
		cfgStore:   cfgStore,
		stateStore: stateStore,
		artifacts:  make(map[string][]byte),
		downloads:  make(map[string]int),
	}

	env.server = httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		env.mu.Lock()
		data, ok := env.artifacts[r.URL.Path]
		if ok {
			env.downloads[r.URL.Path]++
		}
		env.mu.Unlock()
		if !ok {
			http.NotFound(w, r)
			return
		}
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write(data)
	}))
	t.Cleanup(env.server.Close)

	dl := download.New(env.server.Client(), "Rainstaller/0.1.0")
	det := steam.NewDetector(func() (string, error) { return "", nil })
	env.engine = NewEngine(cfgStore, stateStore, dl, det, func(name string, payload any) {
		env.eventsMu.Lock()
		env.events = append(env.events, name)
		env.eventsMu.Unlock()
	})
	return env
}

func (e *testEnv) addArtifact(path string, data []byte) (string, string) {
	e.mu.Lock()
	e.artifacts[path] = data
	e.mu.Unlock()
	sum := sha256.Sum256(data)
	return e.server.URL + path, hex.EncodeToString(sum[:])
}

func (e *testEnv) downloadCount(path string) int {
	e.mu.Lock()
	defer e.mu.Unlock()
	return e.downloads[path]
}

func (e *testEnv) game() catalog.Game {
	return catalog.Game{
		ID:     e.gameID,
		Name:   "Test Game",
		Detect: catalog.GameDetect{Executable: e.exeName},
	}
}

func (e *testEnv) readGameFile(rel string) ([]byte, error) {
	return os.ReadFile(filepath.Join(e.gameDir, filepath.FromSlash(rel)))
}

func (e *testEnv) writeGameFile(rel string, data []byte) {
	e.t.Helper()
	p := filepath.Join(e.gameDir, filepath.FromSlash(rel))
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		e.t.Fatalf("mkdir %s: %v", rel, err)
	}
	if err := os.WriteFile(p, data, 0o644); err != nil {
		e.t.Fatalf("write %s: %v", rel, err)
	}
}

func makeZip(t *testing.T, files map[string]string) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for name, content := range files {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatalf("zip create %s: %v", name, err)
		}
		if _, err := w.Write([]byte(content)); err != nil {
			t.Fatalf("zip write %s: %v", name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("zip close: %v", err)
	}
	return buf.Bytes()
}

func fileMod(id, gameID, version, role, url, sha, targetDir, targetName string, requires ...string) catalog.Mod {
	return catalog.Mod{
		ID:       id,
		GameID:   gameID,
		Name:     id,
		Version:  version,
		Role:     role,
		Requires: requires,
		Download: catalog.ModDownload{
			URL:      url,
			Filename: targetName,
			SHA256:   sha,
		},
		Install: catalog.ModInstall{
			Type:       "file",
			TargetDir:  targetDir,
			TargetName: targetName,
		},
	}
}

func archiveMod(id, gameID, version, role, url, sha, filename, targetDir string, preserve []string, requires ...string) catalog.Mod {
	return catalog.Mod{
		ID:       id,
		GameID:   gameID,
		Name:     id,
		Version:  version,
		Role:     role,
		Requires: requires,
		Download: catalog.ModDownload{
			URL:      url,
			Filename: filename,
			SHA256:   sha,
		},
		Install: catalog.ModInstall{
			Type:          "archive",
			TargetDir:     targetDir,
			PreservePaths: preserve,
		},
	}
}

func TestInstallDiamondDependencyGraphInstallsSharedDepOnce(t *testing.T) {
	env := newTestEnv(t)

	urlD, shaD := env.addArtifact("/d.dll", []byte("D"))
	urlB, shaB := env.addArtifact("/b.dll", []byte("B"))
	urlC, shaC := env.addArtifact("/c.dll", []byte("C"))
	urlA, shaA := env.addArtifact("/a.dll", []byte("A"))

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("d", env.gameID, "1.0.0", "framework", urlD, shaD, "BepInEx/core", "d.dll"),
			fileMod("b", env.gameID, "1.0.0", "library", urlB, shaB, "BepInEx/plugins", "b.dll", "d"),
			fileMod("c", env.gameID, "1.0.0", "library", urlC, shaC, "BepInEx/plugins", "c.dll", "d"),
			fileMod("a", env.gameID, "1.0.0", "mod", urlA, shaA, "BepInEx/plugins", "a.dll", "b", "c"),
		},
	}

	res, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "a")
	if err != nil {
		t.Fatalf("InstallMod(a) error: %v", err)
	}
	wantOrder := []string{"d", "b", "c", "a"}
	if !reflect.DeepEqual(res.Installed, wantOrder) {
		t.Fatalf("Installed order = %v, want %v", res.Installed, wantOrder)
	}
	if got := env.downloadCount("/d.dll"); got != 1 {
		t.Fatalf("d.dll download count = %d, want 1", got)
	}

	st, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load: %v", err)
	}
	gs := st.Games[env.gameID]
	for _, id := range wantOrder {
		m := gs.Mods[id]
		if m == nil || !m.Enabled {
			t.Fatalf("expected mod %q installed and enabled, got %+v", id, m)
		}
	}
}

func TestInstallCollisionCaseInsensitiveAbortsWithoutMutatingGame(t *testing.T) {
	env := newTestEnv(t)

	url1, sha1 := env.addArtifact("/m1.dll", []byte("mod1"))
	url2, sha2 := env.addArtifact("/m2.dll", []byte("mod2"))

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("mod1", env.gameID, "1.0.0", "mod", url1, sha1, "BepInEx/plugins", "HUD.dll"),
			fileMod("mod2", env.gameID, "1.0.0", "mod", url2, sha2, "bepinex/plugins", "hud.dll"),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "mod1"); err != nil {
		t.Fatalf("InstallMod(mod1) error: %v", err)
	}

	stateBefore, err := os.ReadFile(env.cfgStore.StatePath())
	if err != nil {
		t.Fatalf("read state before: %v", err)
	}

	_, err = env.engine.InstallMod(context.Background(), cat, env.gameID, "mod2")
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeConflict {
		t.Fatalf("expected ERR_CONFLICT, got %v", err)
	}
	if !strings.Contains(appErr.Message, "mod1") && appErr.Details["conflictModId"] != "mod1" {
		t.Fatalf("expected conflict error to identify mod1, got %+v", appErr)
	}
	if _, ok := appErr.Details["path"]; !ok {
		t.Fatalf("expected conflict error details to include path, got %+v", appErr.Details)
	}

	got, err := env.readGameFile("BepInEx/plugins/HUD.dll")
	if err != nil || string(got) != "mod1" {
		t.Fatalf("HUD.dll = %q (err=%v), want mod1", got, err)
	}
	stateAfter, err := os.ReadFile(env.cfgStore.StatePath())
	if err != nil {
		t.Fatalf("read state after: %v", err)
	}
	if !bytes.Equal(stateBefore, stateAfter) {
		t.Fatal("state.json was mutated on collision abort")
	}
}

func TestInstallBackupAndDisableRestoreByteForByte(t *testing.T) {
	env := newTestEnv(t)

	origBytes := []byte("original-winhttp-bytes-12345")
	env.writeGameFile("winhttp.dll", origBytes)

	fwZip := makeZip(t, map[string]string{
		"winhttp.dll":          "bepinex-winhttp",
		"BepInEx/core/lib.dll": "bepinex-core",
	})
	urlFW, shaFW := env.addArtifact("/fw.zip", fwZip)

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("bepinex", env.gameID, "5.4.0", "framework", urlFW, shaFW, "fw.zip", "", nil),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "bepinex"); err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}

	// Verify backup file created.
	cfg, err := env.cfgStore.Load()
	if err != nil {
		t.Fatalf("config Load: %v", err)
	}
	bakPath := filepath.Join(env.cfgStore.BackupsDir(cfg), env.gameID, state.BackupFilename("winhttp.dll"))
	bakData, err := os.ReadFile(bakPath)
	if err != nil || !bytes.Equal(bakData, origBytes) {
		t.Fatalf("backup mismatch: err=%v got=%q want=%q", err, bakData, origBytes)
	}

	// Disable should remove mod files, prune empty dirs, restore original winhttp.dll, delete .bak.
	disabled, err := env.engine.DisableMod(context.Background(), env.gameID, "bepinex", false)
	if err != nil {
		t.Fatalf("DisableMod error: %v", err)
	}
	if !reflect.DeepEqual(disabled, []string{"bepinex"}) {
		t.Fatalf("disabled = %v, want [bepinex]", disabled)
	}

	restored, err := env.readGameFile("winhttp.dll")
	if err != nil || !bytes.Equal(restored, origBytes) {
		t.Fatalf("winhttp.dll after disable: err=%v got=%q want=%q", err, restored, origBytes)
	}
	if _, err := os.Stat(filepath.Join(env.gameDir, "BepInEx")); !os.IsNotExist(err) {
		t.Fatalf("expected empty BepInEx dir to be pruned, stat err=%v", err)
	}
	if _, err := os.Stat(bakPath); !os.IsNotExist(err) {
		t.Fatalf("expected .bak blob to be deleted after restore, stat err=%v", err)
	}

	// Vault stays intact and EnableMod works offline (shut down TLS server first).
	env.server.Close()
	enabled, err := env.engine.EnableMod(context.Background(), env.gameID, "bepinex", false)
	if err != nil {
		t.Fatalf("offline EnableMod error: %v", err)
	}
	if !reflect.DeepEqual(enabled, []string{"bepinex"}) {
		t.Fatalf("enabled = %v, want [bepinex]", enabled)
	}
	redeployed, err := env.readGameFile("winhttp.dll")
	if err != nil || string(redeployed) != "bepinex-winhttp" {
		t.Fatalf("winhttp.dll after re-enable: err=%v got=%q", err, redeployed)
	}
	if _, err := env.readGameFile("BepInEx/core/lib.dll"); err != nil {
		t.Fatalf("core lib missing after re-enable: %v", err)
	}
}

func TestConfigPreservationUntrackedAndUserEditedSurviveDisableEnable(t *testing.T) {
	env := newTestEnv(t)

	modZip := makeZip(t, map[string]string{
		"BepInEx/plugins/mod.dll": "dll-v1",
		"BepInEx/config/mod.cfg":  "default=true",
	})
	urlMod, shaMod := env.addArtifact("/mod.zip", modZip)
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("mymod", env.gameID, "1.0.0", "mod", urlMod, shaMod, "mod.zip", "", nil),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "mymod"); err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}

	// User edits preserved config and runtime creates an untracked file.
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("default=false\ncustom=1"))
	env.writeGameFile("BepInEx/config/user.cfg", []byte("runtime-generated"))

	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "mymod", false); err != nil {
		t.Fatalf("DisableMod error: %v", err)
	}
	if _, err := env.readGameFile("BepInEx/plugins/mod.dll"); !os.IsNotExist(err) {
		t.Fatalf("expected non-preserved plugin dll removed on disable, err=%v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || string(got) != "default=false\ncustom=1" {
		t.Fatalf("edited mod.cfg did not survive disable: err=%v got=%q", err, got)
	}
	if got, err := env.readGameFile("BepInEx/config/user.cfg"); err != nil || string(got) != "runtime-generated" {
		t.Fatalf("untracked user.cfg did not survive disable: err=%v got=%q", err, got)
	}

	// Re-enable must NOT overwrite edited mod.cfg.
	if _, err := env.engine.EnableMod(context.Background(), env.gameID, "mymod", false); err != nil {
		t.Fatalf("EnableMod error: %v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || string(got) != "default=false\ncustom=1" {
		t.Fatalf("edited mod.cfg was overwritten on enable: err=%v got=%q", err, got)
	}
	if got, err := env.readGameFile("BepInEx/plugins/mod.dll"); err != nil || string(got) != "dll-v1" {
		t.Fatalf("plugin dll not redeployed on enable: err=%v got=%q", err, got)
	}
}

func TestDisableTransitiveDependentsRequiresCascadeThenUndeploysReverseOrder(t *testing.T) {
	env := newTestEnv(t)

	urlF, shaF := env.addArtifact("/f.dll", []byte("F"))
	urlL, shaL := env.addArtifact("/l.dll", []byte("L"))
	urlP, shaP := env.addArtifact("/p.dll", []byte("P"))

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("framework", env.gameID, "1.0.0", "framework", urlF, shaF, "BepInEx/core", "f.dll"),
			fileMod("lib", env.gameID, "1.0.0", "library", urlL, shaL, "BepInEx/plugins", "l.dll", "framework"),
			fileMod("plugin", env.gameID, "1.0.0", "mod", urlP, shaP, "BepInEx/plugins", "p.dll", "lib"),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "plugin"); err != nil {
		t.Fatalf("InstallMod(plugin) error: %v", err)
	}

	_, err := env.engine.DisableMod(context.Background(), env.gameID, "framework", false)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeDependents {
		t.Fatalf("expected ERR_DEPENDENTS, got %v", err)
	}
	rawDeps, ok := appErr.Details["dependents"].([]string)
	if !ok {
		t.Fatalf("expected []string dependents detail, got %T (%+v)", appErr.Details["dependents"], appErr.Details)
	}
	if !reflect.DeepEqual(rawDeps, []string{"plugin", "lib"}) {
		t.Fatalf("dependents = %v, want [plugin lib]", rawDeps)
	}

	disabled, err := env.engine.DisableMod(context.Background(), env.gameID, "framework", true)
	if err != nil {
		t.Fatalf("DisableMod cascade error: %v", err)
	}
	wantDisabled := []string{"plugin", "lib", "framework"}
	if !reflect.DeepEqual(disabled, wantDisabled) {
		t.Fatalf("disabled order = %v, want %v", disabled, wantDisabled)
	}
	for _, rel := range []string{"BepInEx/core/f.dll", "BepInEx/plugins/l.dll", "BepInEx/plugins/p.dll"} {
		if _, err := env.readGameFile(rel); !os.IsNotExist(err) {
			t.Fatalf("expected %s removed, err=%v", rel, err)
		}
	}
}

func TestEnableWithDisabledDepReturnsMissingDepsUnlessFlagSet(t *testing.T) {
	env := newTestEnv(t)

	urlF, shaF := env.addArtifact("/f.dll", []byte("F"))
	urlP, shaP := env.addArtifact("/p.dll", []byte("P"))

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("framework", env.gameID, "1.0.0", "framework", urlF, shaF, "BepInEx/core", "f.dll"),
			fileMod("plugin", env.gameID, "1.0.0", "mod", urlP, shaP, "BepInEx/plugins", "p.dll", "framework"),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "plugin"); err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "framework", true); err != nil {
		t.Fatalf("DisableMod cascade error: %v", err)
	}

	_, err := env.engine.EnableMod(context.Background(), env.gameID, "plugin", false)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeMissingDeps {
		t.Fatalf("expected ERR_MISSING_DEPS, got %v", err)
	}

	enabled, err := env.engine.EnableMod(context.Background(), env.gameID, "plugin", true)
	if err != nil {
		t.Fatalf("EnableMod(enableDeps=true) error: %v", err)
	}
	if !reflect.DeepEqual(enabled, []string{"framework", "plugin"}) {
		t.Fatalf("enabled order = %v, want [framework plugin]", enabled)
	}
}

func TestInstallFrameworkIntoUnmanagedBepInExReturnsNotice(t *testing.T) {
	env := newTestEnv(t)

	env.writeGameFile("BepInEx/core/old.dll", []byte("unmanaged-old"))
	fwZip := makeZip(t, map[string]string{
		"BepInEx/core/old.dll": "managed-new",
		"winhttp.dll":          "managed-winhttp",
	})
	urlFW, shaFW := env.addArtifact("/fw.zip", fwZip)

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("bepinex", env.gameID, "5.4.0", "framework", urlFW, shaFW, "fw.zip", "", nil),
		},
	}

	res, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "bepinex")
	if err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}
	if len(res.Notices) == 0 {
		t.Fatal("expected non-empty Notices when installing framework into unmanaged BepInEx/")
	}

	cfg, err := env.cfgStore.Load()
	if err != nil {
		t.Fatalf("config Load: %v", err)
	}
	bakPath := filepath.Join(env.cfgStore.BackupsDir(cfg), env.gameID, state.BackupFilename("BepInEx/core/old.dll"))
	bak, err := os.ReadFile(bakPath)
	if err != nil || string(bak) != "unmanaged-old" {
		t.Fatalf("expected unmanaged old.dll backup, err=%v got=%q", err, bak)
	}
}

func TestInstallMidCopyFailureRollsBackPartialWrites(t *testing.T) {
	env := newTestEnv(t)

	origFirst := []byte("orig-first-file")
	env.writeGameFile("a_first.dll", origFirst)

	// Place a regular file where subdir "sub" needs to be created so copying "sub/b_second.dll" fails.
	env.writeGameFile("sub", []byte("blocking-file"))

	modZip := makeZip(t, map[string]string{
		"a_first.dll":      "new-first-file",
		"sub/b_second.dll": "new-second-file",
	})
	urlMod, shaMod := env.addArtifact("/partial.zip", modZip)

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("partial", env.gameID, "1.0.0", "mod", urlMod, shaMod, "partial.zip", "", nil),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "partial"); err == nil {
		t.Fatal("expected InstallMod error when 2nd file destination dir is blocked by a file")
	}

	// 1st file backup must be restored byte-for-byte.
	gotFirst, err := env.readGameFile("a_first.dll")
	if err != nil || !bytes.Equal(gotFirst, origFirst) {
		t.Fatalf("a_first.dll was not rolled back: err=%v got=%q want=%q", err, gotFirst, origFirst)
	}

	// Blocking file untouched and backup blob cleaned up.
	gotSub, err := env.readGameFile("sub")
	if err != nil || string(gotSub) != "blocking-file" {
		t.Fatalf("blocking file changed: err=%v got=%q", err, gotSub)
	}
	cfg, _ := env.cfgStore.Load()
	bakPath := filepath.Join(env.cfgStore.BackupsDir(cfg), env.gameID, state.BackupFilename("a_first.dll"))
	if _, err := os.Stat(bakPath); !os.IsNotExist(err) {
		t.Fatalf("expected rollback to remove backup blob %s, stat err=%v", bakPath, err)
	}

	// state.json must remain untouched (absent since nothing was previously installed).
	if _, err := os.Stat(env.cfgStore.StatePath()); !os.IsNotExist(err) {
		t.Fatalf("expected state.json untouched/absent after rollback, stat err=%v", err)
	}
}

func TestInstallRejectsMissingGameExecutableAndUnsupportedStrategy(t *testing.T) {
	env := newTestEnv(t)

	urlM, shaM := env.addArtifact("/m.dll", []byte("M"))
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			{
				ID:                  "weird",
				GameID:              env.gameID,
				Name:                "Weird",
				Version:             "1.0.0",
				UnsupportedStrategy: true,
				Download:            catalog.ModDownload{URL: urlM, Filename: "m.dll", SHA256: shaM},
				Install:             catalog.ModInstall{Type: "future-v2"},
			},
			fileMod("good", env.gameID, "1.0.0", "mod", urlM, shaM, "BepInEx/plugins", "m.dll"),
		},
	}

	_, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "weird")
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected ERR_VALIDATION for unsupported strategy, got %v", err)
	}

	if err := os.Remove(filepath.Join(env.gameDir, env.exeName)); err != nil {
		t.Fatalf("remove exe: %v", err)
	}
	_, err = env.engine.InstallMod(context.Background(), cat, env.gameID, "good")
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeGameExeMissing {
		t.Fatalf("expected ERR_GAME_EXE_MISSING, got %v", err)
	}
}

func TestDisablePartialFailurePreservesBackupForSafeRetry(t *testing.T) {
	env := newTestEnv(t)

	origBytes := []byte("original-unowned-winhttp-bytes")
	env.writeGameFile("a_winhttp.dll", origBytes)

	modZip := makeZip(t, map[string]string{
		"a_winhttp.dll": "mod-winhttp",
		"z_locked.dll":  "mod-locked",
	})
	urlMod, shaMod := env.addArtifact("/locktest.zip", modZip)
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("lockmod", env.gameID, "1.0.0", "framework", urlMod, shaMod, "locktest.zip", "", nil),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "lockmod"); err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}

	cfg, err := env.cfgStore.Load()
	if err != nil {
		t.Fatalf("config Load: %v", err)
	}
	bakPath := filepath.Join(env.cfgStore.BackupsDir(cfg), env.gameID, state.BackupFilename("a_winhttp.dll"))

	// Hold z_locked.dll open so os.Remove fails on Windows (sharing violation).
	lockedPath := filepath.Join(env.gameDir, "z_locked.dll")
	lockFile, err := os.Open(lockedPath)
	if err != nil {
		t.Fatalf("open z_locked.dll to simulate lock: %v", err)
	}
	closed := false
	defer func() {
		if !closed {
			_ = lockFile.Close()
		}
	}()

	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "lockmod", false); err == nil {
		t.Fatal("expected DisableMod to fail while z_locked.dll is held open")
	}

	// Backup blob and state.json backup entry must remain intact until state commits.
	if bak, err := os.ReadFile(bakPath); err != nil || !bytes.Equal(bak, origBytes) {
		t.Fatalf("backup blob lost or altered on failed DisableMod: err=%v got=%q", err, bak)
	}
	stMid, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load after failed disable: %v", err)
	}
	gsMid := stMid.Games[env.gameID]
	if !gsMid.Mods["lockmod"].Enabled {
		t.Fatal("expected lockmod to stay enabled after partial DisableMod failure")
	}
	if _, ok := gsMid.Backups[state.NormalizePathKey("a_winhttp.dll")]; !ok {
		t.Fatal("expected backup entry to stay in state.json after partial DisableMod failure")
	}

	// Release lock and retry DisableMod.
	if err := lockFile.Close(); err != nil {
		t.Fatalf("close lockFile: %v", err)
	}
	closed = true

	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "lockmod", false); err != nil {
		t.Fatalf("retry DisableMod error: %v", err)
	}

	got, err := env.readGameFile("a_winhttp.dll")
	if err != nil || !bytes.Equal(got, origBytes) {
		t.Fatalf("original unowned a_winhttp.dll lost on retry: err=%v got=%q want=%q", err, got, origBytes)
	}
	if _, err := env.readGameFile("z_locked.dll"); !os.IsNotExist(err) {
		t.Fatalf("expected z_locked.dll removed on retry, err=%v", err)
	}
	if _, err := os.Stat(bakPath); !os.IsNotExist(err) {
		t.Fatalf("expected backup blob deleted after successful commit, err=%v", err)
	}
	stAfter, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load after retry: %v", err)
	}
	if stAfter.Games[env.gameID].Mods["lockmod"].Enabled {
		t.Fatal("expected lockmod disabled after retry")
	}
	if len(stAfter.Games[env.gameID].Backups) != 0 {
		t.Fatalf("expected empty Backups after retry, got %+v", stAfter.Games[env.gameID].Backups)
	}
}

func TestEnableModRedeploysPreservedConfigAfterUnmodifiedDisableRestoredUnownedFile(t *testing.T) {
	env := newTestEnv(t)

	origCfg := []byte("preexisting-unowned-config=1")
	env.writeGameFile("BepInEx/config/mod.cfg", origCfg)

	modZip := makeZip(t, map[string]string{
		"BepInEx/config/mod.cfg": "mod-default-config=2",
	})
	urlMod, shaMod := env.addArtifact("/cfgmod.zip", modZip)
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("cfgmod", env.gameID, "1.0.0", "mod", urlMod, shaMod, "cfgmod.zip", "", nil),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "cfgmod"); err != nil {
		t.Fatalf("InstallMod error: %v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || string(got) != "mod-default-config=2" {
		t.Fatalf("mod.cfg after install: err=%v got=%q", err, got)
	}

	// Disable unmodified -> restores pre-existing unowned file, clears PreservedOnDisable, deletes backup.
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "cfgmod", false); err != nil {
		t.Fatalf("DisableMod error: %v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || !bytes.Equal(got, origCfg) {
		t.Fatalf("mod.cfg after unmodified disable: err=%v got=%q want=%q", err, got, origCfg)
	}
	stAfterDisable, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load: %v", err)
	}
	if stAfterDisable.Games[env.gameID].Mods["cfgmod"].Files[0].PreservedOnDisable {
		t.Fatal("expected PreservedOnDisable=false after unmodified disable")
	}

	// Enable -> must re-back up restored unowned file and re-deploy mod config from vault.
	if _, err := env.engine.EnableMod(context.Background(), env.gameID, "cfgmod", false); err != nil {
		t.Fatalf("EnableMod error: %v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || string(got) != "mod-default-config=2" {
		t.Fatalf("mod.cfg after re-enable: err=%v got=%q, want mod-default-config=2", err, got)
	}
	cfg, err := env.cfgStore.Load()
	if err != nil {
		t.Fatalf("config Load: %v", err)
	}
	bakPath := filepath.Join(env.cfgStore.BackupsDir(cfg), env.gameID, state.BackupFilename("BepInEx/config/mod.cfg"))
	if bak, err := os.ReadFile(bakPath); err != nil || !bytes.Equal(bak, origCfg) {
		t.Fatalf("expected original unowned config re-backed up on enable: err=%v got=%q", err, bak)
	}

	// Second unmodified disable -> must restore original unowned file cleanly again.
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "cfgmod", false); err != nil {
		t.Fatalf("second DisableMod error: %v", err)
	}
	if got, err := env.readGameFile("BepInEx/config/mod.cfg"); err != nil || !bytes.Equal(got, origCfg) {
		t.Fatalf("mod.cfg after second disable: err=%v got=%q want=%q", err, got, origCfg)
	}
	if _, err := os.Stat(bakPath); !os.IsNotExist(err) {
		t.Fatalf("expected backup blob deleted after second disable, err=%v", err)
	}
}

func TestInstallConcurrentDifferentGamesPreserveBothInState(t *testing.T) {
	env := newTestEnv(t)

	gameDirB := filepath.Join(filepath.Dir(env.gameDir), "gameB")
	if err := os.MkdirAll(gameDirB, 0o755); err != nil {
		t.Fatalf("mkdir gameDirB: %v", err)
	}
	if err := os.WriteFile(filepath.Join(gameDirB, env.exeName), []byte("exeB"), 0o644); err != nil {
		t.Fatalf("write exeB: %v", err)
	}
	if _, err := env.cfgStore.Update(config.ConfigPatch{
		GameFolders: map[string]string{"gameB": gameDirB},
	}); err != nil {
		t.Fatalf("update config gameB: %v", err)
	}

	urlA, shaA := env.addArtifact("/ga.dll", []byte("A"))
	urlB, shaB := env.addArtifact("/gb.dll", []byte("B"))
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games: []catalog.Game{
			env.game(),
			{ID: "gameB", Name: "Game B", Detect: catalog.GameDetect{Executable: env.exeName}},
		},
		Mods: []catalog.Mod{
			fileMod("modA", env.gameID, "1.0.0", "mod", urlA, shaA, "BepInEx/plugins", "a.dll"),
			fileMod("modB", "gameB", "1.0.0", "mod", urlB, shaB, "BepInEx/plugins", "b.dll"),
		},
	}

	var wg sync.WaitGroup
	errCh := make(chan error, 2)
	wg.Add(2)
	go func() {
		defer wg.Done()
		if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "modA"); err != nil {
			errCh <- err
		}
	}()
	go func() {
		defer wg.Done()
		if _, err := env.engine.InstallMod(context.Background(), cat, "gameB", "modB"); err != nil {
			errCh <- err
		}
	}()
	wg.Wait()
	close(errCh)

	for err := range errCh {
		t.Fatalf("concurrent InstallMod error: %v", err)
	}

	st, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load: %v", err)
	}
	if st.Games[env.gameID] == nil || st.Games[env.gameID].Mods["modA"] == nil {
		t.Fatalf("gameA modA missing after concurrent install: %+v", st.Games)
	}
	if st.Games["gameB"] == nil || st.Games["gameB"].Mods["modB"] == nil {
		t.Fatalf("gameB modB missing after concurrent install: %+v", st.Games)
	}
}

func TestStageModVersionUsesSafeTempFile(t *testing.T) {
	env := newTestEnv(t)
	urlBin, shaBin := env.addArtifact("/escape.bin", []byte("payload"))
	cfg, err := env.cfgStore.Load()
	if err != nil {
		t.Fatalf("load cfg: %v", err)
	}
	v := env.engine.vaultFor(cfg)

	parentDir := t.TempDir()
	tmpDir := filepath.Join(parentDir, "dl-tmp")
	if err := os.MkdirAll(tmpDir, 0o755); err != nil {
		t.Fatalf("mkdir tmpDir: %v", err)
	}

	mod := catalog.Mod{
		ID:      "../evil",
		GameID:  env.gameID,
		Version: "1.0:stream",
		Download: catalog.ModDownload{
			URL:      urlBin,
			Filename: "evil.dll:bad",
			SHA256:   shaBin,
		},
		Install: catalog.ModInstall{Type: "custom"},
	}
	_, err = env.engine.stageModVersion(context.Background(), env.gameID, v, mod, tmpDir)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected CodeValidation for unsupported type, got %v", err)
	}
	if got := env.downloadCount("/escape.bin"); got != 1 {
		t.Fatalf("expected 1 download, got %d", got)
	}
	if entries, err := os.ReadDir(tmpDir); err != nil || len(entries) != 0 {
		t.Fatalf("expected tmpDir empty after cleanup, err=%v entries=%v", err, entries)
	}
	if entries, err := os.ReadDir(parentDir); err != nil || len(entries) != 1 || entries[0].Name() != "dl-tmp" {
		t.Fatalf("unexpected files in parentDir (possible traversal): err=%v entries=%v", err, entries)
	}
	for _, tc := range []struct {
		ext  string
		want bool
	}{
		{".dll", true},
		{".zip", true},
		{".tar_1", true},
		{"", false},
		{".", false},
		{".dll:stream", false},
		{".d/x", false},
		{".thisextensionistoolong", false},
	} {
		if got := isSafeDownloadExt(tc.ext); got != tc.want {
			t.Errorf("isSafeDownloadExt(%q) = %v, want %v", tc.ext, got, tc.want)
		}
	}
}
