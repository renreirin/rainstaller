package catalog

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
)

func minimalValidCatalog() *Catalog {
	return &Catalog{
		SchemaVersion: 1,
		CatalogID:     "test-catalog",
		CatalogName:   "Test Catalog",
		UpdatedAt:     "2026-12-24T00:00:00Z",
		Games: []Game{
			{
				ID:   "gtfo",
				Name: "GTFO",
				Detect: GameDetect{
					SteamAppID:      493520,
					SteamFolderName: "GTFO",
					Executable:      "GTFO.exe",
				},
			},
			{
				ID:   "repo",
				Name: "R.E.P.O.",
				Detect: GameDetect{
					SteamAppID:      3241660,
					SteamFolderName: "REPO",
					Executable:      "REPO.exe",
				},
			},
		},
		Mods: []Mod{
			{
				ID:      "gtfo-bepinex",
				GameID:  "gtfo",
				Name:    "BepInExPack GTFO",
				Summary: "Framework",
				Version: "3.2.2",
				Role:    "framework",
				Download: ModDownload{
					URL:      "https://cdn.example.com/gtfo/BepInExPack.zip",
					Filename: "BepInExPack.zip",
					SHA256:   strings.Repeat("a", 64),
				},
				Install: ModInstall{
					Type:      "archive",
					TargetDir: ".",
				},
			},
		},
	}
}

func TestValidateValidExampleCatalog(t *testing.T) {
	raw, err := os.ReadFile(filepath.Join("..", "..", "docs", "catalog.example.json"))
	if err != nil {
		t.Fatalf("read catalog.example.json: %v", err)
	}
	var cat Catalog
	if err := json.Unmarshal(raw, &cat); err != nil {
		t.Fatalf("unmarshal catalog.example.json: %v", err)
	}
	if err := Validate(&cat); err != nil {
		t.Fatalf("Validate(example) failed: %v", err)
	}
}

func TestValidateRejectsHigherSchemaVersion(t *testing.T) {
	cat := minimalValidCatalog()
	cat.SchemaVersion = 2

	err := Validate(cat)
	appErr, ok := errs.As(err)
	if !ok {
		t.Fatalf("expected AppError, got %v", err)
	}
	if appErr.Code != errs.CodeSchemaUnsupported {
		t.Fatalf("expected code %q, got %q", errs.CodeSchemaUnsupported, appErr.Code)
	}
	if !strings.Contains(appErr.Message, "Please update Rainstaller to read this catalog") {
		t.Fatalf("unexpected message: %q", appErr.Message)
	}
}

func TestValidateRejectsCyclicAndCrossGameDeps(t *testing.T) {
	makeMod := func(id, gameID string, reqs ...string) Mod {
		return Mod{
			ID:       id,
			GameID:   gameID,
			Name:     id,
			Summary:  "s",
			Version:  "1.0.0",
			Requires: reqs,
			Download: ModDownload{
				URL:      "https://cdn.example.com/" + id + ".dll",
				Filename: id + ".dll",
			},
			Install: ModInstall{
				Type:      "file",
				TargetDir: "BepInEx/plugins",
			},
		}
	}

	cases := []struct {
		name string
		mods []Mod
	}{
		{
			name: "2-node cycle",
			mods: []Mod{
				makeMod("a", "gtfo", "b"),
				makeMod("b", "gtfo", "a"),
			},
		},
		{
			name: "3-node cycle",
			mods: []Mod{
				makeMod("a", "gtfo", "b"),
				makeMod("b", "gtfo", "c"),
				makeMod("c", "gtfo", "a"),
			},
		},
		{
			name: "self cycle",
			mods: []Mod{
				makeMod("a", "gtfo", "a"),
			},
		},
		{
			name: "missing dependency ID",
			mods: []Mod{
				makeMod("a", "gtfo", "does-not-exist"),
			},
		},
		{
			name: "cross-game dependency ID",
			mods: []Mod{
				makeMod("gtfo-a", "gtfo", "repo-b"),
				makeMod("repo-b", "repo"),
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			cat := minimalValidCatalog()
			cat.Mods = tc.mods
			err := Validate(cat)
			appErr, ok := errs.As(err)
			if !ok {
				t.Fatalf("expected AppError, got %v", err)
			}
			if appErr.Code != errs.CodeValidation {
				t.Fatalf("expected %q, got %q (%s)", errs.CodeValidation, appErr.Code, appErr.Message)
			}
		})
	}
}

func TestValidateRejectsNonHTTPSAndBadSHA256(t *testing.T) {
	t.Run("http download URL rejected", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods[0].Download.URL = "http://cdn.example.com/file.zip"
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for http:// URL")
		}
	})

	t.Run("invalid short sha256 rejected", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods[0].Download.SHA256 = "0123456789"
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for invalid sha256")
		}
	})

	t.Run("invalid non-hex sha256 rejected", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods[0].Download.SHA256 = strings.Repeat("z", 64)
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for non-hex sha256")
		}
	})

	t.Run("empty sha256 allowed", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods[0].Download.SHA256 = ""
		if err := Validate(cat); err != nil {
			t.Fatalf("expected empty sha256 to be allowed, got %v", err)
		}
	})
}

func TestValidateMarksUnknownInstallStrategyUnsupported(t *testing.T) {
	cat := minimalValidCatalog()
	cat.Mods[0].Install.Type = "minecraft-prism"
	if err := Validate(cat); err != nil {
		t.Fatalf("expected unknown install.type to be tolerated, got %v", err)
	}
	if !cat.Mods[0].UnsupportedStrategy {
		t.Fatal("expected UnsupportedStrategy == true for unknown install.type")
	}

	// Ensure a known install.type resets any stale UnsupportedStrategy flag.
	cat.Mods[0].Install.Type = "file"
	if err := Validate(cat); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cat.Mods[0].UnsupportedStrategy {
		t.Fatal("expected UnsupportedStrategy == false for known install.type")
	}
}

func TestClientFetchETagCacheAndForceRefresh(t *testing.T) {
	cat := minimalValidCatalog()
	payload, err := json.Marshal(cat)
	if err != nil {
		t.Fatalf("marshal catalog: %v", err)
	}

	var reqCount atomic.Int32
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		n := reqCount.Add(1)
		if ua := r.Header.Get("User-Agent"); ua != config.UserAgent {
			t.Errorf("expected User-Agent %q, got %q", config.UserAgent, ua)
		}
		switch n {
		case 1:
			w.Header().Set("ETag", `"v1"`)
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write(payload)
		case 2:
			if inm := r.Header.Get("If-None-Match"); inm != `"v1"` {
				t.Errorf("expected If-None-Match %q, got %q", `"v1"`, inm)
			}
			w.WriteHeader(http.StatusNotModified)
		case 3:
			if cc := r.Header.Get("Cache-Control"); cc != "no-cache" {
				t.Errorf("expected Cache-Control no-cache, got %q", cc)
			}
			if inm := r.Header.Get("If-None-Match"); inm != "" {
				t.Errorf("expected no If-None-Match on force refresh, got %q", inm)
			}
			w.Header().Set("ETag", `"v2"`)
			w.Header().Set("Content-Type", "application/json")
			_, _ = w.Write(payload)
		}
	}))

	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	client := NewClient(srv.Client(), cachePath, config.UserAgent)

	// 1) Initial remote fetch writes cache.
	res1, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", false)
	if err != nil {
		t.Fatalf("Fetch 1 failed: %v", err)
	}
	if res1.Source != "remote" || res1.Catalog == nil || res1.ETag != `"v1"` {
		t.Fatalf("unexpected res1: %+v", res1)
	}
	if _, err := os.Stat(cachePath); err != nil {
		t.Fatalf("expected catalog-cache.json to exist: %v", err)
	}

	// 2) Conditional GET -> 304 returns cached catalog as remote.
	res2, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", false)
	if err != nil {
		t.Fatalf("Fetch 2 failed: %v", err)
	}
	if res2.Source != "remote" || res2.Catalog == nil || res2.Catalog.CatalogID != "test-catalog" {
		t.Fatalf("unexpected res2: %+v", res2)
	}

	// 3) Force refresh sends Cache-Control: no-cache and no If-None-Match.
	res3, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", true)
	if err != nil {
		t.Fatalf("Fetch 3 failed: %v", err)
	}
	if res3.Source != "remote" || res3.ETag != `"v2"` {
		t.Fatalf("unexpected res3: %+v", res3)
	}

	meta, err := client.Meta()
	if err != nil {
		t.Fatalf("Meta failed: %v", err)
	}
	if meta.Source != "remote" || meta.ETag != `"v2"` || meta.GameCount != 2 || meta.ModCount != 1 {
		t.Fatalf("unexpected meta: %+v", meta)
	}

	// 4) Close server -> falls back to cache with OfflineError.
	srv.Close()
	res4, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", false)
	if err != nil {
		t.Fatalf("Fetch 4 (offline fallback) should not return error: %v", err)
	}
	if res4.Source != "cache" || res4.Catalog == nil || res4.OfflineError == "" {
		t.Fatalf("unexpected res4: %+v", res4)
	}
}

func TestClientFetchNoCacheOfflineReturnsNone(t *testing.T) {
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {}))
	httpClient := srv.Client()
	url := srv.URL + "/catalog.json"
	srv.Close()

	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	client := NewClient(httpClient, cachePath, config.UserAgent)

	res, err := client.Fetch(context.Background(), url, false)
	if err != nil {
		t.Fatalf("expected nil error on fresh offline launch, got %v", err)
	}
	if res.Source != "none" || res.Catalog != nil || res.OfflineError == "" {
		t.Fatalf("unexpected offline result: %+v", res)
	}
}

func TestClientFetchCorruptCacheRecoversFromRemote(t *testing.T) {
	cat := minimalValidCatalog()
	payload, _ := json.Marshal(cat)

	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("ETag", `"fresh"`)
		_, _ = w.Write(payload)
	}))
	defer srv.Close()

	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	if err := os.WriteFile(cachePath, []byte("{corrupt"), 0o644); err != nil {
		t.Fatalf("write corrupt cache: %v", err)
	}

	client := NewClient(srv.Client(), cachePath, config.UserAgent)
	res, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", false)
	if err != nil {
		t.Fatalf("Fetch failed: %v", err)
	}
	if res.Source != "remote" || res.Catalog == nil || res.ETag != `"fresh"` {
		t.Fatalf("unexpected res: %+v", res)
	}

	loaded, etag, err := client.LoadCache()
	if err != nil {
		t.Fatalf("LoadCache failed after recovery: %v", err)
	}
	if loaded == nil || etag != `"fresh"` {
		t.Fatalf("expected valid recovered cache, got loaded=%v etag=%q", loaded, etag)
	}
}

func TestClientFetchRejectsHTTPURL(t *testing.T) {
	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	called := false
	rt := roundTripFunc(func(req *http.Request) (*http.Response, error) {
		called = true
		return nil, http.ErrUseLastResponse
	})
	client := NewClient(&http.Client{Transport: rt}, cachePath, config.UserAgent)

	_, err := client.Fetch(context.Background(), "http://example.com/catalog.json", false)
	if err == nil {
		t.Fatal("expected error for http:// catalog URL")
	}
	if called {
		t.Fatal("expected no network request for http:// catalog URL")
	}
}

func TestClientFetchRejectsHTTPRedirect(t *testing.T) {
	httpSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		t.Error("HTTP redirect target must never be contacted")
	}))
	defer httpSrv.Close()

	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, httpSrv.URL+"/catalog.json", http.StatusFound)
	}))
	defer tlsSrv.Close()

	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	client := NewClient(tlsSrv.Client(), cachePath, config.UserAgent)

	_, err := client.Fetch(context.Background(), tlsSrv.URL+"/catalog.json", false)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("expected CodeValidation for HTTPS->HTTP redirect, got %v", err)
	}
	if !strings.HasPrefix(err.Error(), errs.Prefix) {
		t.Fatalf("expected error to start with %q, got %q", errs.Prefix, err.Error())
	}
}

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(req *http.Request) (*http.Response, error) {
	return f(req)
}

func TestValidateRejectsDuplicateIDsAndUnknownGame(t *testing.T) {
	t.Run("duplicate game id", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Games = append(cat.Games, cat.Games[0])
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for duplicate game id")
		}
	})

	t.Run("duplicate mod id", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods = append(cat.Mods, cat.Mods[0])
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for duplicate mod id")
		}
	})

	t.Run("unknown gameId on mod", func(t *testing.T) {
		cat := minimalValidCatalog()
		cat.Mods[0].GameID = "missing-game"
		if err := Validate(cat); err == nil {
			t.Fatal("expected error for unknown gameId")
		}
	})
}

func TestClientFetchInvalidRemotePreservesValidCache(t *testing.T) {
	validPayload, _ := json.Marshal(minimalValidCatalog())
	invalidCat := minimalValidCatalog()
	invalidCat.SchemaVersion = 2
	invalidPayload, _ := json.Marshal(invalidCat)

	var reqCount atomic.Int32
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if reqCount.Add(1) == 1 {
			w.Header().Set("ETag", `"good"`)
			_, _ = w.Write(validPayload)
			return
		}
		_, _ = w.Write(invalidPayload)
	}))
	defer srv.Close()

	cachePath := filepath.Join(t.TempDir(), "catalog-cache.json")
	client := NewClient(srv.Client(), cachePath, config.UserAgent)

	if _, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", false); err != nil {
		t.Fatalf("seed fetch failed: %v", err)
	}
	_, err := client.Fetch(context.Background(), srv.URL+"/catalog.json", true)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeSchemaUnsupported {
		t.Fatalf("expected CodeSchemaUnsupported, got %v", err)
	}

	if loaded, etag, err := client.LoadCache(); err != nil || loaded == nil || etag != `"good"` {
		t.Fatalf("expected valid cache to be preserved, got loaded=%v etag=%q err=%v", loaded, etag, err)
	}
}

func TestValidateRejectsUnsafePathSegmentIDs(t *testing.T) {
	badValues := []string{
		"../evil",
		"a/b",
		`a\b`,
		"a:stream",
		"trailing.",
		"trailing ",
		".",
		"..",
		"a\x00b",
		"CON",
		"nul.txt",
		"COM1.dll",
	}

	for _, bad := range badValues {
		t.Run("game.id="+bad, func(t *testing.T) {
			cat := minimalValidCatalog()
			old := cat.Games[0].ID
			cat.Games[0].ID = bad
			for i := range cat.Mods {
				if cat.Mods[i].GameID == old {
					cat.Mods[i].GameID = bad
				}
			}
			err := Validate(cat)
			appErr, ok := errs.As(err)
			if !ok || appErr.Code != errs.CodeValidation {
				t.Fatalf("Validate(game.id=%q) = %v, want %s", bad, err, errs.CodeValidation)
			}
		})

		t.Run("mod.id="+bad, func(t *testing.T) {
			cat := minimalValidCatalog()
			cat.Mods[0].ID = bad
			err := Validate(cat)
			appErr, ok := errs.As(err)
			if !ok || appErr.Code != errs.CodeValidation {
				t.Fatalf("Validate(mod.id=%q) = %v, want %s", bad, err, errs.CodeValidation)
			}
		})

		t.Run("mod.version="+bad, func(t *testing.T) {
			cat := minimalValidCatalog()
			cat.Mods[0].Version = bad
			err := Validate(cat)
			appErr, ok := errs.As(err)
			if !ok || appErr.Code != errs.CodeValidation {
				t.Fatalf("Validate(mod.version=%q) = %v, want %s", bad, err, errs.CodeValidation)
			}
		})
	}
}
