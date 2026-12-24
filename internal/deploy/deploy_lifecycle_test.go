package deploy

import (
	"context"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/state"
)

func indexOf(ss []string, target string) int {
	for i, s := range ss {
		if s == target {
			return i
		}
	}
	return -1
}

func TestUpdateModStagesBeforeSwappingAndPreservesStateAndConfigs(t *testing.T) {
	env := newTestEnv(t)

	// Pre-existing game files that will be backed up by v1.0.0.
	env.writeGameFile("BepInEx/plugins/old-backedup.dll", []byte("orig-old-backed"))
	env.writeGameFile("BepInEx/plugins/shared-backedup.dll", []byte("orig-shared-backed"))

	v1Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll":            "main-v1",
		"BepInEx/plugins/old-only.dll":        "old-only-v1",
		"BepInEx/plugins/old-backedup.dll":    "old-backed-v1",
		"BepInEx/plugins/shared-backedup.dll": "shared-backed-v1",
		"BepInEx/config/mod.cfg":              "cfg-default-v1",
		"BepInEx/config/default.cfg":          "default-v1",
	})
	urlV1, shaV1 := env.addArtifact("/mod-v1.zip", v1Zip)

	catV1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("my-mod", env.gameID, "1.0.0", "mod", urlV1, shaV1, "mod-v1.zip", "", nil),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "my-mod"); err != nil {
		t.Fatalf("InstallMod v1: %v", err)
	}

	// User edits one preserved config while leaving default.cfg unmodified.
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("user-custom-cfg"))

	cfg, _ := env.cfgStore.Load()
	v1VaultDir := env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "my-mod", "1.0.0")
	v11VaultDir := env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "my-mod", "1.1.0")

	// 1) Failed download (bad sha256) leaves v1.0.0 enabled and intact on disk.
	v11Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll":            "main-v1.1",
		"BepInEx/plugins/new-only.dll":        "new-only-v1.1",
		"BepInEx/plugins/shared-backedup.dll": "shared-backed-v1.1",
		"BepInEx/config/mod.cfg":              "cfg-default-v1.1",
		"BepInEx/config/default.cfg":          "default-v1.1",
	})
	urlV11, shaV11 := env.addArtifact("/mod-v1.1.zip", v11Zip)
	badCat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("my-mod", env.gameID, "1.1.0", "mod", urlV11, strings.Repeat("0", 64), "mod-v1.1.zip", "", nil),
		},
	}
	if err := env.engine.UpdateMod(context.Background(), badCat, env.gameID, "my-mod"); err == nil {
		t.Fatal("expected bad sha256 update to fail")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeSHA256Mismatch {
		t.Fatalf("expected ERR_SHA256_MISMATCH, got %v", err)
	}

	// Missing artifact (HTTP 404) also leaves v1.0.0 intact.
	missingCat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("my-mod", env.gameID, "1.1.0", "mod", env.server.URL+"/missing.zip", shaV11, "mod-v1.1.zip", "", nil),
		},
	}
	if err := env.engine.UpdateMod(context.Background(), missingCat, env.gameID, "my-mod"); err == nil {
		t.Fatal("expected missing URL update to fail")
	}
	if got, _ := env.readGameFile("BepInEx/plugins/main.dll"); string(got) != "main-v1" {
		t.Fatalf("main.dll mutated after failed download: %q", got)
	}
	if !vaultDirExists(v1VaultDir) || vaultDirExists(v11VaultDir) {
		t.Fatalf("vault state corrupted after failed download (v1=%v v1.1=%v)", vaultDirExists(v1VaultDir), vaultDirExists(v11VaultDir))
	}

	// Mid-deploy failure (directory blocking new-only.dll) rolls back main.dll and leaves v1.0.0 state & vault intact.
	blockerDir := filepath.Join(env.gameDir, "BepInEx/plugins/new-only.dll")
	if err := os.MkdirAll(filepath.Join(blockerDir, "sub"), 0o755); err != nil {
		t.Fatalf("mkdir blocker: %v", err)
	}
	catV11 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("my-mod", env.gameID, "1.1.0", "mod", urlV11, shaV11, "mod-v1.1.zip", "", nil),
		},
	}
	if err := env.engine.UpdateMod(context.Background(), catV11, env.gameID, "my-mod"); err == nil {
		t.Fatal("expected UpdateMod to fail when new-only.dll is a directory")
	}
	if got, _ := env.readGameFile("BepInEx/plugins/main.dll"); string(got) != "main-v1" {
		t.Fatalf("main.dll not rolled back after mid-deploy error: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/old-only.dll"); string(got) != "old-only-v1" {
		t.Fatalf("old-only.dll removed despite failed update: %q", got)
	}
	if st, _ := env.stateStore.Load(); st.Games[env.gameID].Mods["my-mod"].Version != "1.0.0" {
		t.Fatalf("state version mutated after failed update: %s", st.Games[env.gameID].Mods["my-mod"].Version)
	}
	if !vaultDirExists(v1VaultDir) || vaultDirExists(v11VaultDir) {
		t.Fatalf("vault state corrupted after mid-deploy error (v1=%v v1.1=%v)", vaultDirExists(v1VaultDir), vaultDirExists(v11VaultDir))
	}
	_ = os.RemoveAll(blockerDir)

	// 2) Valid v1.1.0 update.
	if err := env.engine.UpdateMod(context.Background(), catV11, env.gameID, "my-mod"); err != nil {
		t.Fatalf("UpdateMod v1.1: %v", err)
	}

	if got, _ := env.readGameFile("BepInEx/plugins/main.dll"); string(got) != "main-v1.1" {
		t.Fatalf("main.dll = %q, want main-v1.1", got)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/new-only.dll"); string(got) != "new-only-v1.1" {
		t.Fatalf("new-only.dll = %q, want new-only-v1.1", got)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "user-custom-cfg" {
		t.Fatalf("user-edited preserved config overwritten: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/config/default.cfg"); string(got) != "default-v1.1" {
		t.Fatalf("unmodified preserved config not updated: %q", got)
	}
	if _, err := env.readGameFile("BepInEx/plugins/old-only.dll"); !os.IsNotExist(err) {
		t.Fatalf("old-only.dll should be removed, err=%v", err)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/old-backedup.dll"); string(got) != "orig-old-backed" {
		t.Fatalf("old-backedup.dll backup not restored: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/shared-backedup.dll"); string(got) != "shared-backed-v1.1" {
		t.Fatalf("shared-backedup.dll = %q, want shared-backed-v1.1", got)
	}
	if vaultDirExists(v1VaultDir) {
		t.Fatalf("superseded vault v1.0.0 dir should be removed")
	}
	if !vaultDirExists(v11VaultDir) {
		t.Fatalf("new vault v1.1.0 dir missing")
	}

	st, err := env.stateStore.Load()
	if err != nil {
		t.Fatalf("state Load: %v", err)
	}
	gs := st.Games[env.gameID]
	mod := gs.Mods["my-mod"]
	if mod.Version != "1.1.0" || !mod.Enabled || mod.Status != "ok" {
		t.Fatalf("unexpected mod state after update: %+v", mod)
	}
	// old-backedup backup should be removed, shared-backedup backup must remain, main.dll must NOT be backed up.
	oldKey := state.NormalizePathKey("BepInEx/plugins/old-backedup.dll")
	sharedKey := state.NormalizePathKey("BepInEx/plugins/shared-backedup.dll")
	mainKey := state.NormalizePathKey("BepInEx/plugins/main.dll")
	if _, exists := gs.Backups[oldKey]; exists {
		t.Fatalf("old-backedup backup entry should be removed after restore")
	}
	if _, exists := gs.Backups[sharedKey]; !exists {
		t.Fatalf("shared-backedup backup entry must be preserved")
	}
	if _, exists := gs.Backups[mainKey]; exists {
		t.Fatalf("main.dll should not have been falsely backed up during UpdateMod")
	}

	// 3) Disabled mod update swaps version & vault dir WITHOUT deploying to game dir.
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "my-mod", false); err != nil {
		t.Fatalf("DisableMod: %v", err)
	}
	v2Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll": "main-v2",
		"BepInEx/config/mod.cfg":   "cfg-default-v2",
	})
	urlV2, shaV2 := env.addArtifact("/mod-v2.zip", v2Zip)
	catV2 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("my-mod", env.gameID, "2.0.0", "mod", urlV2, shaV2, "mod-v2.zip", "", nil),
		},
	}
	if err := env.engine.UpdateMod(context.Background(), catV2, env.gameID, "my-mod"); err != nil {
		t.Fatalf("UpdateMod disabled v2: %v", err)
	}
	if _, err := env.readGameFile("BepInEx/plugins/main.dll"); !os.IsNotExist(err) {
		t.Fatalf("disabled UpdateMod must not deploy main.dll, err=%v", err)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "user-custom-cfg" {
		t.Fatalf("disabled UpdateMod touched user config: %q", got)
	}
	v2VaultDir := env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "my-mod", "2.0.0")
	if vaultDirExists(v11VaultDir) || !vaultDirExists(v2VaultDir) {
		t.Fatalf("expected v1.1.0 removed and v2.0.0 staged (v1.1=%v v2=%v)", vaultDirExists(v11VaultDir), vaultDirExists(v2VaultDir))
	}
	st, _ = env.stateStore.Load()
	mod = st.Games[env.gameID].Mods["my-mod"]
	if mod.Version != "2.0.0" || mod.Enabled {
		t.Fatalf("unexpected disabled updated mod state: %+v", mod)
	}
	// Re-enabling after disabled update must still preserve user-edited mod.cfg.
	if _, err := env.engine.EnableMod(context.Background(), env.gameID, "my-mod", false); err != nil {
		t.Fatalf("EnableMod v2: %v", err)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/main.dll"); string(got) != "main-v2" {
		t.Fatalf("main.dll after EnableMod = %q, want main-v2", got)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "user-custom-cfg" {
		t.Fatalf("user config overwritten on EnableMod after disabled UpdateMod: %q", got)
	}
}

func TestUpdateModHandlesServer500AndConflictWithoutCorruption(t *testing.T) {
	env := newTestEnv(t)

	origHandler := env.server.Config.Handler
	fail500 := false
	env.server.Config.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if fail500 {
			http.Error(w, "boom", http.StatusInternalServerError)
			return
		}
		origHandler.ServeHTTP(w, r)
	})

	urlA1, shaA1 := env.addArtifact("/a1.dll", []byte("a1"))
	urlB1, shaB1 := env.addArtifact("/b1.dll", []byte("b1"))
	cat1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("a", env.gameID, "1.0.0", "mod", urlA1, shaA1, "BepInEx/plugins", "a.dll"),
			fileMod("b", env.gameID, "1.0.0", "mod", urlB1, shaB1, "BepInEx/plugins", "b.dll"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat1, env.gameID, "a"); err != nil {
		t.Fatalf("install a: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), cat1, env.gameID, "b"); err != nil {
		t.Fatalf("install b: %v", err)
	}

	fail500 = true
	catFail := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("a", env.gameID, "2.0.0", "mod", urlA1, shaA1, "BepInEx/plugins", "a.dll"),
		},
	}
	if err := env.engine.UpdateMod(context.Background(), catFail, env.gameID, "a"); err == nil {
		t.Fatal("expected HTTP 500 failure")
	}
	fail500 = false

	// Collision: a v2.0.0 tries to claim b.dll (case-insensitively).
	urlA2, shaA2 := env.addArtifact("/a2.zip", makeZip(t, map[string]string{
		"BepInEx/plugins/a.dll": "a2",
		"bepinex/plugins/B.DLL": "conflict",
	}))
	catConflict := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("a", env.gameID, "2.0.0", "mod", urlA2, shaA2, "a2.zip", "", nil),
		},
	}
	err := env.engine.UpdateMod(context.Background(), catConflict, env.gameID, "a")
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeConflict {
		t.Fatalf("expected ERR_CONFLICT, got %v", err)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/a.dll"); string(got) != "a1" {
		t.Fatalf("a.dll changed on conflict: %q", got)
	}
	cfg, _ := env.cfgStore.Load()
	if vaultDirExists(env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "a", "2.0.0")) {
		t.Fatalf("conflicting staged vault dir a/2.0.0 was not cleaned up")
	}
}

func TestUpdateAllUsesExactStringInequalityAndTopoOrder(t *testing.T) {
	env := newTestEnv(t)

	urlFw1, shaFw1 := env.addArtifact("/fw1.dll", []byte("fw1"))
	urlPl1, shaPl1 := env.addArtifact("/pl1.dll", []byte("pl1"))
	urlSame, shaSame := env.addArtifact("/same.dll", []byte("same"))
	urlBad1, shaBad1 := env.addArtifact("/bad1.dll", []byte("bad1"))

	catV1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("fw", env.gameID, "5.4.2100", "framework", urlFw1, shaFw1, "BepInEx/core", "fw.dll"),
			fileMod("plugin", env.gameID, "1.0.0", "mod", urlPl1, shaPl1, "BepInEx/plugins", "pl.dll", "fw"),
			fileMod("same", env.gameID, "1.0.0", "mod", urlSame, shaSame, "BepInEx/plugins", "same.dll"),
			fileMod("failing", env.gameID, "1.0.0", "mod", urlBad1, shaBad1, "BepInEx/plugins", "bad.dll"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "plugin"); err != nil {
		t.Fatalf("install plugin+fw: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "same"); err != nil {
		t.Fatalf("install same: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "failing"); err != nil {
		t.Fatalf("install failing: %v", err)
	}

	urlFw2, shaFw2 := env.addArtifact("/fw2.dll", []byte("fw2"))
	urlPl2, shaPl2 := env.addArtifact("/pl2.dll", []byte("pl2"))
	// fw rolled back from "5.4.2100" to "5.4.2000"; plugin depends on fw.
	catV2 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("plugin", env.gameID, "1.1.0", "mod", urlPl2, shaPl2, "BepInEx/plugins", "pl.dll", "fw"),
			fileMod("fw", env.gameID, "5.4.2000", "framework", urlFw2, shaFw2, "BepInEx/core", "fw.dll"),
			fileMod("same", env.gameID, "1.0.0", "mod", urlSame, shaSame, "BepInEx/plugins", "same.dll"),
			fileMod("failing", env.gameID, "2.0.0", "mod", urlBad1, strings.Repeat("f", 64), "BepInEx/plugins", "bad.dll"),
		},
	}

	res, err := env.engine.UpdateAll(context.Background(), catV2, env.gameID)
	if err != nil {
		t.Fatalf("UpdateAll: %v", err)
	}
	fwIdx := indexOf(res.Updated, "fw")
	plIdx := indexOf(res.Updated, "plugin")
	if fwIdx < 0 || plIdx < 0 || fwIdx >= plIdx {
		t.Fatalf("expected fw before plugin in Updated, got %v", res.Updated)
	}
	if indexOf(res.Updated, "same") >= 0 {
		t.Fatalf("unchanged mod 'same' should not be updated, got %v", res.Updated)
	}
	if appErr := res.Failed["failing"]; appErr == nil || appErr.Code != errs.CodeSHA256Mismatch {
		t.Fatalf("expected failing mod ERR_SHA256_MISMATCH in Failed, got %+v", res.Failed)
	}
	st, _ := env.stateStore.Load()
	if st.Games[env.gameID].Mods["fw"].Version != "5.4.2000" {
		t.Fatalf("fw version = %s, want 5.4.2000", st.Games[env.gameID].Mods["fw"].Version)
	}
	if st.Games[env.gameID].Mods["failing"].Version != "1.0.0" {
		t.Fatalf("failing mod version should remain 1.0.0, got %s", st.Games[env.gameID].Mods["failing"].Version)
	}
}

func TestUninstallCascadeAndModifiedConfigOption(t *testing.T) {
	env := newTestEnv(t)

	urlFw, shaFw := env.addArtifact("/fw.dll", []byte("fw"))
	urlLib, shaLib := env.addArtifact("/lib.dll", []byte("lib"))
	urlPlug, shaPlug := env.addArtifact("/plug.zip", makeZip(t, map[string]string{
		"BepInEx/plugins/plug.dll": "plug",
		"BepInEx/config/mod.cfg":   "cfg-default",
	}))
	urlDis, shaDis := env.addArtifact("/dis.zip", makeZip(t, map[string]string{
		"BepInEx/plugins/dis.dll": "dis",
		"BepInEx/config/dis.cfg":  "dis-default",
	}))

	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("fw", env.gameID, "1.0.0", "framework", urlFw, shaFw, "BepInEx/core", "fw.dll"),
			fileMod("lib", env.gameID, "1.0.0", "library", urlLib, shaLib, "BepInEx/plugins", "lib.dll", "fw"),
			archiveMod("plug", env.gameID, "1.0.0", "mod", urlPlug, shaPlug, "plug.zip", "", nil, "lib"),
			archiveMod("dis", env.gameID, "1.0.0", "mod", urlDis, shaDis, "dis.zip", "", nil, "lib"),
		},
	}

	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "plug"); err != nil {
		t.Fatalf("install plug: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "dis"); err != nil {
		t.Fatalf("install dis: %v", err)
	}

	// Edit configs on both plug (enabled) and dis (soon disabled).
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("plug-user-edit"))
	env.writeGameFile("BepInEx/config/dis.cfg", []byte("dis-user-edit"))
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "dis", false); err != nil {
		t.Fatalf("disable dis: %v", err)
	}

	// Without cascade, uninstalling fw must report ALL transitive installed dependents (both enabled & disabled).
	_, err := env.engine.UninstallMod(context.Background(), env.gameID, "fw", false, false)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeDependents {
		t.Fatalf("expected ERR_DEPENDENTS, got %v", err)
	}
	deps, _ := appErr.Details["dependents"].([]string)
	if indexOf(deps, "lib") < 0 || indexOf(deps, "plug") < 0 || indexOf(deps, "dis") < 0 {
		t.Fatalf("expected transitive dependents lib, plug, dis; got %v", deps)
	}

	// Cascade with removeModifiedConfigs=false keeps user-edited BepInEx/config/mod.cfg, deletes vaults and state.
	removed, err := env.engine.UninstallMod(context.Background(), env.gameID, "fw", true, false)
	if err != nil {
		t.Fatalf("UninstallMod cascade: %v", err)
	}
	if indexOf(removed, "plug") >= indexOf(removed, "lib") || indexOf(removed, "dis") >= indexOf(removed, "lib") || indexOf(removed, "lib") >= indexOf(removed, "fw") {
		t.Fatalf("expected reverse topo uninstall order, got %v", removed)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "plug-user-edit" {
		t.Fatalf("expected preserved mod.cfg kept, got %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/config/dis.cfg"); string(got) != "dis-user-edit" {
		t.Fatalf("expected disabled preserved dis.cfg kept, got %q", got)
	}
	cfg, _ := env.cfgStore.Load()
	v := env.engine.vaultFor(cfg)
	for _, id := range []string{"fw", "lib", "plug", "dis"} {
		if vaultDirExists(v.ModDir(env.gameID, id)) {
			t.Fatalf("vault dir for %q should be removed", id)
		}
	}
	st, _ := env.stateStore.Load()
	if len(st.Games[env.gameID].Mods) != 0 {
		t.Fatalf("expected empty mods state, got %+v", st.Games[env.gameID].Mods)
	}

	// Remove leftover user configs from the previous uninstall so reinstall starts clean,
	// then verify removeModifiedConfigs=true deletes modified configs for both enabled & disabled mods.
	_ = os.Remove(filepath.Join(env.gameDir, "BepInEx/config/mod.cfg"))
	_ = os.Remove(filepath.Join(env.gameDir, "BepInEx/config/dis.cfg"))
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "plug"); err != nil {
		t.Fatalf("reinstall plug: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "dis"); err != nil {
		t.Fatalf("reinstall dis: %v", err)
	}
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("plug-user-edit-2"))
	env.writeGameFile("BepInEx/config/dis.cfg", []byte("dis-user-edit-2"))
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "dis", false); err != nil {
		t.Fatalf("disable dis again: %v", err)
	}
	if _, err := env.engine.UninstallMod(context.Background(), env.gameID, "plug", false, true); err != nil {
		t.Fatalf("uninstall plug removeModifiedConfigs=true: %v", err)
	}
	if _, err := env.readGameFile("BepInEx/config/mod.cfg"); !os.IsNotExist(err) {
		t.Fatalf("expected modified mod.cfg removed for enabled uninstall, err=%v", err)
	}
	if _, err := env.engine.UninstallMod(context.Background(), env.gameID, "dis", false, true); err != nil {
		t.Fatalf("uninstall dis removeModifiedConfigs=true: %v", err)
	}
	if _, err := env.readGameFile("BepInEx/config/dis.cfg"); !os.IsNotExist(err) {
		t.Fatalf("expected modified dis.cfg removed for disabled uninstall, err=%v", err)
	}
}

func TestReconcileFastDriftCheckVerifyAndRepairFromVaultOrRedownload(t *testing.T) {
	env := newTestEnv(t)

	z := makeZip(t, map[string]string{
		"BepInEx/plugins/a.dll": "alpha-dll",
		"BepInEx/plugins/b.dll": "bravo-dll",
		"BepInEx/config/m.cfg":  "cfg-orig",
	})
	urlZ, shaZ := env.addArtifact("/m.zip", z)
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			archiveMod("m", env.gameID, "1.0.0", "mod", urlZ, shaZ, "m.zip", "", nil),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("install m: %v", err)
	}

	// Editing preserved config must NOT trigger drift.
	env.writeGameFile("BepInEx/config/m.cfg", []byte("cfg-user-changed"))
	gs, err := env.engine.ReconcileGame(env.gameID)
	if err != nil {
		t.Fatalf("ReconcileGame: %v", err)
	}
	if gs.Mods["m"].Status != "ok" {
		t.Fatalf("expected status ok after editing preserved config, got %q", gs.Mods["m"].Status)
	}
	vres, err := env.engine.VerifyModIntegrity(env.gameID, "m")
	if err != nil {
		t.Fatalf("VerifyModIntegrity: %v", err)
	}
	if !vres.OK || !reflect.DeepEqual(vres.ModifiedConfigs, []string{"BepInEx/config/m.cfg"}) {
		t.Fatalf("unexpected verify result for preserved config edit: %+v", vres)
	}

	// Delete a.dll and corrupt b.dll -> drifted.
	if err := os.Remove(filepath.Join(env.gameDir, "BepInEx/plugins/a.dll")); err != nil {
		t.Fatalf("remove a.dll: %v", err)
	}
	env.writeGameFile("BepInEx/plugins/b.dll", []byte("CORRUPTED!"))

	gs, err = env.engine.ReconcileGame(env.gameID)
	if err != nil {
		t.Fatalf("ReconcileGame drifted: %v", err)
	}
	if gs.Mods["m"].Status != "drifted" {
		t.Fatalf("expected status drifted, got %q", gs.Mods["m"].Status)
	}

	vres, err = env.engine.VerifyModIntegrity(env.gameID, "m")
	if err != nil {
		t.Fatalf("VerifyModIntegrity drifted: %v", err)
	}
	if vres.OK || vres.VaultMissing ||
		!reflect.DeepEqual(vres.Missing, []string{"BepInEx/plugins/a.dll"}) ||
		!reflect.DeepEqual(vres.Corrupted, []string{"BepInEx/plugins/b.dll"}) ||
		!reflect.DeepEqual(vres.ModifiedConfigs, []string{"BepInEx/config/m.cfg"}) {
		t.Fatalf("unexpected verify result: %+v", vres)
	}

	// Repair from vault (no re-download) restores a.dll and b.dll while leaving user config intact.
	beforeDL := env.downloadCount("/m.zip")
	if err := env.engine.RepairMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("RepairMod from vault: %v", err)
	}
	if got := env.downloadCount("/m.zip"); got != beforeDL {
		t.Fatalf("RepairMod should not re-download when vault exists (got %d want %d)", got, beforeDL)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/a.dll"); string(got) != "alpha-dll" {
		t.Fatalf("a.dll not repaired: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/b.dll"); string(got) != "bravo-dll" {
		t.Fatalf("b.dll not repaired: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/config/m.cfg"); string(got) != "cfg-user-changed" {
		t.Fatalf("preserved config overwritten during repair: %q", got)
	}
	st, _ := env.stateStore.Load()
	if st.Games[env.gameID].Mods["m"].Status != "ok" {
		t.Fatalf("expected status ok after repair, got %q", st.Games[env.gameID].Mods["m"].Status)
	}

	// Delete vault dir and a.dll -> missing-vault, RepairMod re-downloads.
	cfg, _ := env.cfgStore.Load()
	if err := os.RemoveAll(env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "m", "1.0.0")); err != nil {
		t.Fatalf("remove vault dir: %v", err)
	}
	_ = os.Remove(filepath.Join(env.gameDir, "BepInEx/plugins/a.dll"))

	gs, err = env.engine.ReconcileGame(env.gameID)
	if err != nil {
		t.Fatalf("ReconcileGame missing vault: %v", err)
	}
	if gs.Mods["m"].Status != "missing-vault" {
		t.Fatalf("expected status missing-vault, got %q", gs.Mods["m"].Status)
	}
	vres, err = env.engine.VerifyModIntegrity(env.gameID, "m")
	if err != nil {
		t.Fatalf("VerifyModIntegrity missing vault: %v", err)
	}
	if vres.OK || !vres.VaultMissing {
		t.Fatalf("expected VaultMissing=true, got %+v", vres)
	}
	if err := env.engine.RepairMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("RepairMod redownload: %v", err)
	}
	if got := env.downloadCount("/m.zip"); got != beforeDL+1 {
		t.Fatalf("expected RepairMod to re-download once (got %d want %d)", got, beforeDL+1)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/a.dll"); string(got) != "alpha-dll" {
		t.Fatalf("a.dll not restored after redownload repair: %q", got)
	}
	st, _ = env.stateStore.Load()
	if st.Games[env.gameID].Mods["m"].Status != "ok" {
		t.Fatalf("expected status ok after redownload repair, got %q", st.Games[env.gameID].Mods["m"].Status)
	}
}

func TestSetGameFolderBlocksWhenModsEnabled(t *testing.T) {
	env := newTestEnv(t)

	otherDir := filepath.Join(t.TempDir(), "other-game")
	if err := os.MkdirAll(otherDir, 0o755); err != nil {
		t.Fatalf("mkdir otherDir: %v", err)
	}

	urlM, shaM := env.addArtifact("/m.dll", []byte("mod-bytes"))
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("m", env.gameID, "1.0.0", "mod", urlM, shaM, "BepInEx/plugins", "m.dll"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("install m: %v", err)
	}

	if err := env.engine.SetGameFolder(env.gameID, otherDir); err == nil {
		t.Fatal("expected SetGameFolder blocked with enabled mod")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeEnabledModsExist {
		t.Fatalf("expected ERR_ENABLED_MODS_EXIST, got %v", err)
	}
	if err := env.engine.ResetGameFolder(env.gameID); err == nil {
		t.Fatal("expected ResetGameFolder blocked with enabled mod")
	} else if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeEnabledModsExist {
		t.Fatalf("expected ERR_ENABLED_MODS_EXIST, got %v", err)
	}

	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "m", false); err != nil {
		t.Fatalf("DisableMod: %v", err)
	}
	if err := env.engine.SetGameFolder(env.gameID, otherDir); err != nil {
		t.Fatalf("SetGameFolder after disable: %v", err)
	}
	cfg, _ := env.cfgStore.Load()
	if !samePath(cfg.GameFolders[env.gameID], otherDir) {
		t.Fatalf("config GameFolders = %q, want %q", cfg.GameFolders[env.gameID], otherDir)
	}
	st, _ := env.stateStore.Load()
	if !samePath(st.Games[env.gameID].DeployedRoot, otherDir) {
		t.Fatalf("state DeployedRoot = %q, want %q", st.Games[env.gameID].DeployedRoot, otherDir)
	}

	if err := env.engine.ResetGameFolder(env.gameID); err != nil {
		t.Fatalf("ResetGameFolder after disable: %v", err)
	}
	cfg, _ = env.cfgStore.Load()
	if _, exists := cfg.GameFolders[env.gameID]; exists {
		t.Fatalf("expected game folder deleted from config, got %q", cfg.GameFolders[env.gameID])
	}
	st, _ = env.stateStore.Load()
	if st.Games[env.gameID].DeployedRoot != "" {
		t.Fatalf("expected DeployedRoot cleared, got %q", st.Games[env.gameID].DeployedRoot)
	}
}

func TestSetVaultRootMigratesAndClearsOrphans(t *testing.T) {
	env := newTestEnv(t)

	// Create a backed-up game file so backups/ has real data too.
	env.writeGameFile("BepInEx/plugins/m.dll", []byte("original-game-dll"))
	urlM, shaM := env.addArtifact("/m.dll", []byte("mod-payload-12345"))
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("m", env.gameID, "1.0.0", "mod", urlM, shaM, "BepInEx/plugins", "m.dll"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("install m: %v", err)
	}

	cfg, _ := env.cfgStore.Load()
	oldVaultDir := env.cfgStore.VaultDir(cfg)
	oldBackupsDir := env.cfgStore.BackupsDir(cfg)

	// Block with ERR_BUSY while an op holds opMu.RLock().
	newRoot := filepath.Join(t.TempDir(), "custom-storage")
	env.engine.opMu.RLock()
	err := env.engine.SetVaultRoot(context.Background(), newRoot)
	env.engine.opMu.RUnlock()
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeBusy {
		t.Fatalf("expected ERR_BUSY when op is active, got %v", err)
	}

	// Migrate vault & backups.
	if err := env.engine.SetVaultRoot(context.Background(), newRoot); err != nil {
		t.Fatalf("SetVaultRoot: %v", err)
	}
	newCfg, _ := env.cfgStore.Load()
	if !samePath(newCfg.VaultRoot, newRoot) {
		t.Fatalf("config VaultRoot = %q, want %q", newCfg.VaultRoot, newRoot)
	}
	if _, err := os.Stat(oldVaultDir); !os.IsNotExist(err) {
		t.Fatalf("old vault dir should be removed, err=%v", err)
	}
	if _, err := os.Stat(oldBackupsDir); !os.IsNotExist(err) {
		t.Fatalf("old backups dir should be removed, err=%v", err)
	}
	newVaultDir := env.cfgStore.VaultDir(newCfg)
	newBackupsDir := env.cfgStore.BackupsDir(newCfg)
	if !vaultDirExists(filepath.Join(newVaultDir, env.gameID, "m", "1.0.0")) {
		t.Fatalf("migrated vault payload missing")
	}
	env.eventsMu.Lock()
	sawMigrate := false
	for _, ev := range env.events {
		if ev == "storage:migrate" {
			sawMigrate = true
			break
		}
	}
	env.eventsMu.Unlock()
	if !sawMigrate {
		t.Fatalf("expected storage:migrate event to be emitted")
	}

	// Seed orphans in new vault and backups dirs.
	orphanVaultFile := filepath.Join(newVaultDir, env.gameID, "m", "0.9.0", "stale.dll")
	orphanStagingFile := filepath.Join(newVaultDir, ".dl-temp", "part.bin")
	orphanBakFile := filepath.Join(newBackupsDir, env.gameID, "deadbeef.bak")
	for p, data := range map[string]string{
		orphanVaultFile:   "orphan-vault",
		orphanStagingFile: "orphan-dl",
		orphanBakFile:     "orphan-bak",
	} {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatalf("mkdir orphan %s: %v", p, err)
		}
		if err := os.WriteFile(p, []byte(data), 0o644); err != nil {
			t.Fatalf("write orphan %s: %v", p, err)
		}
	}

	wantOrphanBytes := int64(len("orphan-vault") + len("orphan-dl") + len("orphan-bak"))
	stats, err := env.engine.GetStorageStats()
	if err != nil {
		t.Fatalf("GetStorageStats: %v", err)
	}
	if !samePath(stats.VaultRoot, newRoot) {
		t.Fatalf("stats.VaultRoot = %q, want %q", stats.VaultRoot, newRoot)
	}
	if stats.OrphanBytes != wantOrphanBytes {
		t.Fatalf("stats.OrphanBytes = %d, want %d", stats.OrphanBytes, wantOrphanBytes)
	}
	if stats.VaultBytes <= int64(len("mod-payload-12345")) {
		t.Fatalf("unexpected stats.VaultBytes = %d", stats.VaultBytes)
	}
	if stats.BackupBytes <= int64(len("original-game-dll")) {
		t.Fatalf("unexpected stats.BackupBytes = %d", stats.BackupBytes)
	}

	freed, err := env.engine.ClearOrphanCache()
	if err != nil {
		t.Fatalf("ClearOrphanCache: %v", err)
	}
	if freed != wantOrphanBytes {
		t.Fatalf("freed = %d, want %d", freed, wantOrphanBytes)
	}
	for _, p := range []string{orphanVaultFile, orphanStagingFile, orphanBakFile} {
		if _, err := os.Stat(p); !os.IsNotExist(err) {
			t.Fatalf("orphan %s should have been deleted, err=%v", p, err)
		}
	}
	// Active vault and backup files remain intact.
	if !vaultDirExists(filepath.Join(newVaultDir, env.gameID, "m", "1.0.0")) {
		t.Fatalf("active vault dir was deleted by ClearOrphanCache")
	}
	st, _ := env.stateStore.Load()
	bakName := st.Games[env.gameID].Backups[state.NormalizePathKey("BepInEx/plugins/m.dll")].BackupFile
	if _, err := os.Stat(filepath.Join(newBackupsDir, env.gameID, bakName)); err != nil {
		t.Fatalf("active backup file was deleted by ClearOrphanCache: %v", err)
	}
}

func TestUpdateModPreservedConfigVerifyAndRepair(t *testing.T) {
	env := newTestEnv(t)

	v1Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll": "main-v1",
		"BepInEx/config/mod.cfg":   "cfg-v1",
	})
	urlV1, shaV1 := env.addArtifact("/pc-v1.zip", v1Zip)
	catV1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("pc-mod", env.gameID, "1.0.0", "mod", urlV1, shaV1, "pc-v1.zip", "", nil)},
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "pc-mod"); err != nil {
		t.Fatalf("InstallMod v1: %v", err)
	}
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("cfg-user-edited"))

	// Enabled update to v1.1.0: state.json must record H(cfg-v1.1) while keeping user's file.
	v11Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll": "main-v1.1",
		"BepInEx/config/mod.cfg":   "cfg-v1.1-default",
	})
	urlV11, shaV11 := env.addArtifact("/pc-v1.1.zip", v11Zip)
	catV11 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("pc-mod", env.gameID, "1.1.0", "mod", urlV11, shaV11, "pc-v1.1.zip", "", nil)},
	}
	if err := env.engine.UpdateMod(context.Background(), catV11, env.gameID, "pc-mod"); err != nil {
		t.Fatalf("UpdateMod enabled v1.1: %v", err)
	}
	vres, err := env.engine.VerifyModIntegrity(env.gameID, "pc-mod")
	if err != nil {
		t.Fatalf("VerifyModIntegrity after enabled update: %v", err)
	}
	if !vres.OK || vres.VaultMissing || len(vres.Corrupted) != 0 || !reflect.DeepEqual(vres.ModifiedConfigs, []string{"BepInEx/config/mod.cfg"}) {
		t.Fatalf("unexpected verify result after enabled update: %+v", vres)
	}
	beforeDL := env.downloadCount("/pc-v1.1.zip")
	if err := env.engine.RepairMod(context.Background(), catV11, env.gameID, "pc-mod"); err != nil {
		t.Fatalf("RepairMod after enabled update: %v", err)
	}
	if got := env.downloadCount("/pc-v1.1.zip"); got != beforeDL {
		t.Fatalf("RepairMod unexpectedly re-downloaded v1.1 (got %d want %d)", got, beforeDL)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "cfg-user-edited" {
		t.Fatalf("user config overwritten after RepairMod: %q", got)
	}

	// Disabled update to v2.0.0: state.json must record H(cfg-v2) while keeping PreservedOnDisable.
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "pc-mod", false); err != nil {
		t.Fatalf("DisableMod: %v", err)
	}
	v2Zip := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll": "main-v2",
		"BepInEx/config/mod.cfg":   "cfg-v2-default-longer",
	})
	urlV2, shaV2 := env.addArtifact("/pc-v2.zip", v2Zip)
	catV2 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("pc-mod", env.gameID, "2.0.0", "mod", urlV2, shaV2, "pc-v2.zip", "", nil)},
	}
	if err := env.engine.UpdateMod(context.Background(), catV2, env.gameID, "pc-mod"); err != nil {
		t.Fatalf("UpdateMod disabled v2: %v", err)
	}
	vres, err = env.engine.VerifyModIntegrity(env.gameID, "pc-mod")
	if err != nil {
		t.Fatalf("VerifyModIntegrity after disabled update: %v", err)
	}
	if !vres.OK || vres.VaultMissing || len(vres.Corrupted) != 0 {
		t.Fatalf("unexpected verify result after disabled update: %+v", vres)
	}
	if _, err := env.engine.EnableMod(context.Background(), env.gameID, "pc-mod", false); err != nil {
		t.Fatalf("EnableMod v2: %v", err)
	}
	if got, _ := env.readGameFile("BepInEx/config/mod.cfg"); string(got) != "cfg-user-edited" {
		t.Fatalf("user config overwritten on EnableMod after disabled update: %q", got)
	}
	vres, err = env.engine.VerifyModIntegrity(env.gameID, "pc-mod")
	if err != nil {
		t.Fatalf("VerifyModIntegrity after re-enable v2: %v", err)
	}
	if !vres.OK || vres.VaultMissing || len(vres.Corrupted) != 0 || !reflect.DeepEqual(vres.ModifiedConfigs, []string{"BepInEx/config/mod.cfg"}) {
		t.Fatalf("unexpected verify result after re-enable v2: %+v", vres)
	}
	beforeDL = env.downloadCount("/pc-v2.zip")
	if err := env.engine.RepairMod(context.Background(), catV2, env.gameID, "pc-mod"); err != nil {
		t.Fatalf("RepairMod after disabled update + enable: %v", err)
	}
	if got := env.downloadCount("/pc-v2.zip"); got != beforeDL {
		t.Fatalf("RepairMod unexpectedly re-downloaded v2 (got %d want %d)", got, beforeDL)
	}
}

func TestOpMuExclusiveBlockingBothDirections(t *testing.T) {
	env := newTestEnv(t)

	urlM, shaM := env.addArtifact("/m.dll", []byte("mod"))
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{fileMod("m", env.gameID, "1.0.0", "mod", urlM, shaM, "BepInEx/plugins", "m.dll")},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "m"); err != nil {
		t.Fatalf("InstallMod: %v", err)
	}

	assertBusy := func(name string, err error) {
		t.Helper()
		if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeBusy {
			t.Fatalf("%s: expected ERR_BUSY, got %v", name, err)
		}
	}

	// Direction 1: normal op holds RLock -> exclusive ops return ERR_BUSY.
	env.engine.opMu.RLock()
	assertBusy("SetVaultRoot", env.engine.SetVaultRoot(context.Background(), filepath.Join(t.TempDir(), "r")))
	_, err := env.engine.ClearOrphanCache()
	assertBusy("ClearOrphanCache", err)
	env.engine.opMu.RUnlock()

	// Direction 2: exclusive op holds Lock -> ALL normal ops return ERR_BUSY.
	otherDir := filepath.Join(t.TempDir(), "other")
	_ = os.MkdirAll(otherDir, 0o755)
	env.engine.opMu.Lock()
	_, err = env.engine.InstallMod(context.Background(), cat, env.gameID, "m")
	assertBusy("InstallMod", err)
	_, err = env.engine.EnableMod(context.Background(), env.gameID, "m", false)
	assertBusy("EnableMod", err)
	_, err = env.engine.DisableMod(context.Background(), env.gameID, "m", false)
	assertBusy("DisableMod", err)
	assertBusy("UpdateMod", env.engine.UpdateMod(context.Background(), cat, env.gameID, "m"))
	_, err = env.engine.UpdateAll(context.Background(), cat, env.gameID)
	assertBusy("UpdateAll", err)
	_, err = env.engine.UninstallMod(context.Background(), env.gameID, "m", false, false)
	assertBusy("UninstallMod", err)
	_, err = env.engine.ReconcileGame(env.gameID)
	assertBusy("ReconcileGame", err)
	_, err = env.engine.VerifyModIntegrity(env.gameID, "m")
	assertBusy("VerifyModIntegrity", err)
	assertBusy("RepairMod", env.engine.RepairMod(context.Background(), cat, env.gameID, "m"))
	assertBusy("SetGameFolder", env.engine.SetGameFolder(env.gameID, otherDir))
	assertBusy("ResetGameFolder", env.engine.ResetGameFolder(env.gameID))
	_, err = env.engine.GetStorageStats()
	assertBusy("GetStorageStats", err)
	env.engine.opMu.Unlock()

	// Unlocked again -> succeeds.
	if vres, err := env.engine.VerifyModIntegrity(env.gameID, "m"); err != nil || !vres.OK {
		t.Fatalf("VerifyModIntegrity after unlock failed: vres=%+v err=%v", vres, err)
	}
}

func TestUpdateModSameVersionFailurePreservesExistingVault(t *testing.T) {
	env := newTestEnv(t)

	urlA1, shaA1 := env.addArtifact("/sv-a1.dll", []byte("a-orig"))
	urlB1, shaB1 := env.addArtifact("/sv-b1.dll", []byte("b-orig"))
	cat1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("a", env.gameID, "1.0.0", "mod", urlA1, shaA1, "BepInEx/plugins", "a.dll"),
			fileMod("b", env.gameID, "1.0.0", "mod", urlB1, shaB1, "BepInEx/plugins", "b.dll"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat1, env.gameID, "a"); err != nil {
		t.Fatalf("install a: %v", err)
	}
	if _, err := env.engine.InstallMod(context.Background(), cat1, env.gameID, "b"); err != nil {
		t.Fatalf("install b: %v", err)
	}

	cfg, _ := env.cfgStore.Load()
	vaultAFile := filepath.Join(env.engine.vaultFor(cfg).ModVersionDir(env.gameID, "a", "1.0.0"), "BepInEx/plugins/a.dll")

	// 1) Same-version update failing collision must leave existing vault intact.
	urlAConflict, shaAConflict := env.addArtifact("/sv-a-conflict.zip", makeZip(t, map[string]string{
		"BepInEx/plugins/a.dll": "a-new-uncommitted",
		"BepInEx/plugins/b.dll": "conflict",
	}))
	catConflict := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("a", env.gameID, "1.0.0", "mod", urlAConflict, shaAConflict, "sv-a-conflict.zip", "", nil)},
	}
	err := env.engine.UpdateMod(context.Background(), catConflict, env.gameID, "a")
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeConflict {
		t.Fatalf("expected ERR_CONFLICT, got %v", err)
	}
	if got, _ := os.ReadFile(vaultAFile); string(got) != "a-orig" {
		t.Fatalf("vault file clobbered after same-version collision failure: %q", got)
	}
	if vres, err := env.engine.VerifyModIntegrity(env.gameID, "a"); err != nil || !vres.OK {
		t.Fatalf("VerifyModIntegrity after same-version collision failed: vres=%+v err=%v", vres, err)
	}

	// 2) Same-version update failing mid-deploy (blocking directory) must keep vault & game dir intact.
	blockerDir := filepath.Join(env.gameDir, "BepInEx/plugins/blocked.dll")
	if err := os.MkdirAll(filepath.Join(blockerDir, "sub"), 0o755); err != nil {
		t.Fatalf("mkdir blocker: %v", err)
	}
	defer os.RemoveAll(blockerDir)

	urlABlocked, shaABlocked := env.addArtifact("/sv-a-blocked.zip", makeZip(t, map[string]string{
		"BepInEx/plugins/a.dll":       "a-new-uncommitted",
		"BepInEx/plugins/blocked.dll": "blocked",
	}))
	catBlocked := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("a", env.gameID, "1.0.0", "mod", urlABlocked, shaABlocked, "sv-a-blocked.zip", "", nil)},
	}
	if err := env.engine.UpdateMod(context.Background(), catBlocked, env.gameID, "a"); err == nil {
		t.Fatal("expected same-version update to fail on blocking directory")
	}
	if got, _ := os.ReadFile(vaultAFile); string(got) != "a-orig" {
		t.Fatalf("vault file clobbered after same-version mid-deploy failure: %q", got)
	}
	if got, _ := env.readGameFile("BepInEx/plugins/a.dll"); string(got) != "a-orig" {
		t.Fatalf("game file not rolled back after same-version mid-deploy failure: %q", got)
	}
	if vres, err := env.engine.VerifyModIntegrity(env.gameID, "a"); err != nil || !vres.OK {
		t.Fatalf("VerifyModIntegrity after same-version mid-deploy failed: vres=%+v err=%v", vres, err)
	}
}

func TestUpdateAllTopoOrderThroughUnchangedIntermediate(t *testing.T) {
	env := newTestEnv(t)

	urlFw1, shaFw1 := env.addArtifact("/tu-fw1.dll", []byte("fw1"))
	urlMid1, shaMid1 := env.addArtifact("/tu-mid1.dll", []byte("mid1"))
	urlPl1, shaPl1 := env.addArtifact("/tu-pl1.dll", []byte("pl1"))
	catV1 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("zzz-fw", env.gameID, "1.0.0", "framework", urlFw1, shaFw1, "BepInEx/core", "fw.dll"),
			fileMod("mid", env.gameID, "1.0.0", "library", urlMid1, shaMid1, "BepInEx/plugins", "mid.dll", "zzz-fw"),
			fileMod("aaa-plugin", env.gameID, "1.0.0", "mod", urlPl1, shaPl1, "BepInEx/plugins", "pl.dll", "mid"),
		},
	}
	if _, err := env.engine.InstallMod(context.Background(), catV1, env.gameID, "aaa-plugin"); err != nil {
		t.Fatalf("install graph: %v", err)
	}

	urlFw2, shaFw2 := env.addArtifact("/tu-fw2.dll", []byte("fw2"))
	urlPl2, shaPl2 := env.addArtifact("/tu-pl2.dll", []byte("pl2"))
	catV2 := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods: []catalog.Mod{
			fileMod("aaa-plugin", env.gameID, "2.0.0", "mod", urlPl2, shaPl2, "BepInEx/plugins", "pl.dll", "mid"),
			fileMod("mid", env.gameID, "1.0.0", "library", urlMid1, shaMid1, "BepInEx/plugins", "mid.dll", "zzz-fw"),
			fileMod("zzz-fw", env.gameID, "2.0.0", "framework", urlFw2, shaFw2, "BepInEx/core", "fw.dll"),
		},
	}

	res, err := env.engine.UpdateAll(context.Background(), catV2, env.gameID)
	if err != nil {
		t.Fatalf("UpdateAll: %v", err)
	}
	want := []string{"zzz-fw", "aaa-plugin"}
	if !reflect.DeepEqual(res.Updated, want) {
		t.Fatalf("UpdateAll order = %v, want %v", res.Updated, want)
	}
}

func TestVerifyModIntegrityDisabledModReportsPreservedModifiedConfig(t *testing.T) {
	env := newTestEnv(t)

	z := makeZip(t, map[string]string{
		"BepInEx/plugins/main.dll": "main-v1",
		"BepInEx/config/mod.cfg":   "cfg-default",
	})
	urlZ, shaZ := env.addArtifact("/disabled-cfg.zip", z)
	cat := &catalog.Catalog{
		SchemaVersion: 1,
		Games:         []catalog.Game{env.game()},
		Mods:          []catalog.Mod{archiveMod("cfg-mod", env.gameID, "1.0.0", "mod", urlZ, shaZ, "disabled-cfg.zip", "", nil)},
	}
	if _, err := env.engine.InstallMod(context.Background(), cat, env.gameID, "cfg-mod"); err != nil {
		t.Fatalf("InstallMod: %v", err)
	}
	env.writeGameFile("BepInEx/config/mod.cfg", []byte("cfg-user-edited"))
	if _, err := env.engine.DisableMod(context.Background(), env.gameID, "cfg-mod", false); err != nil {
		t.Fatalf("DisableMod: %v", err)
	}

	vres, err := env.engine.VerifyModIntegrity(env.gameID, "cfg-mod")
	if err != nil {
		t.Fatalf("VerifyModIntegrity: %v", err)
	}
	if !vres.OK || vres.VaultMissing || len(vres.Missing) != 0 || len(vres.Corrupted) != 0 {
		t.Fatalf("expected OK disabled verify result, got %+v", vres)
	}
	if !reflect.DeepEqual(vres.ModifiedConfigs, []string{"BepInEx/config/mod.cfg"}) {
		t.Fatalf("ModifiedConfigs = %v, want [BepInEx/config/mod.cfg]", vres.ModifiedConfigs)
	}
}

func TestSetGameFolderAndSetVaultRootRejectRelativePaths(t *testing.T) {
	env := newTestEnv(t)

	for _, rel := range []string{"relative/game", "./game", `..\game`} {
		err := env.engine.SetGameFolder(env.gameID, rel)
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation {
			t.Fatalf("SetGameFolder(%q) = %v, want %s", rel, err, errs.CodeValidation)
		}
	}
	for _, rel := range []string{"relative/vault", "./vault", `..\vault`} {
		err := env.engine.SetVaultRoot(context.Background(), rel)
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation {
			t.Fatalf("SetVaultRoot(%q) = %v, want %s", rel, err, errs.CodeValidation)
		}
	}
}
