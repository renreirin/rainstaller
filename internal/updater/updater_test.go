package updater

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
)

func TestCompareVersions(t *testing.T) {
	cases := []struct {
		current string
		latest  string
		want    int
	}{
		{"0.1.0", "v0.2.0", -1},
		{"v0.1.0", "0.1.0", 0},
		{"0.10.0", "0.2.0", 1},
		{"0.1.0-rc.1", "0.1.0", -1},
		{"0.1.0", "0.1.0-rc.1", 1},
		{"1.2", "1.2.0", 0},
		{"v1.2.3", "1.2.3+build.4", 0},
	}

	for _, tc := range cases {
		got := CompareVersions(tc.current, tc.latest)
		if got != tc.want {
			t.Errorf("CompareVersions(%q, %q) = %d, want %d", tc.current, tc.latest, got, tc.want)
		}
	}
}

func TestCheckReleaseParsesAssetsAndSkipsDraftPrerelease(t *testing.T) {
	var gotAccept, gotUA string
	var payload map[string]any

	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotAccept = r.Header.Get("Accept")
		gotUA = r.Header.Get("User-Agent")
		w.Header().Set("Content-Type", "application/json")
		_ = json.NewEncoder(w).Encode(payload)
	}))
	defer srv.Close()

	exeURL := srv.URL + "/download/v0.2.0/Rainstaller.exe"
	shaURL := srv.URL + "/download/v0.2.0/Rainstaller.exe.sha256"

	payload = map[string]any{
		"tag_name":     "v0.2.0",
		"html_url":     "https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0",
		"body":         "Release notes",
		"draft":        false,
		"prerelease":   false,
		"published_at": "2026-12-24T00:00:00Z",
		"assets": []map[string]any{
			{"name": "Rainstaller.exe", "browser_download_url": exeURL},
			{"name": "Rainstaller.exe.sha256", "browser_download_url": shaURL},
		},
	}

	u := New(srv.Client(), srv.URL+"/latest", "0.1.0", config.UserAgent, nil)
	info, err := u.Check(context.Background())
	if err != nil {
		t.Fatalf("Check() error = %v", err)
	}
	if gotAccept != "application/vnd.github+json" {
		t.Fatalf("Accept = %q, want application/vnd.github+json", gotAccept)
	}
	if gotUA != config.UserAgent {
		t.Fatalf("User-Agent = %q, want %q", gotUA, config.UserAgent)
	}
	if !info.HasUpdate {
		t.Fatalf("expected HasUpdate == true, got %+v", info)
	}
	if info.CurrentVersion != "0.1.0" || info.LatestVersion != "v0.2.0" {
		t.Fatalf("unexpected versions: %+v", info)
	}
	if info.ExeURL != exeURL || info.SHA256URL != shaURL || info.Notes != "Release notes" {
		t.Fatalf("unexpected release fields: %+v", info)
	}

	// Draft must be skipped.
	payload["draft"] = true
	info, err = u.Check(context.Background())
	if err != nil {
		t.Fatalf("Check(draft) error = %v", err)
	}
	if info.HasUpdate {
		t.Fatalf("expected HasUpdate == false for draft, got %+v", info)
	}

	// Prerelease must be skipped.
	payload["draft"] = false
	payload["prerelease"] = true
	info, err = u.Check(context.Background())
	if err != nil {
		t.Fatalf("Check(prerelease) error = %v", err)
	}
	if info.HasUpdate {
		t.Fatalf("expected HasUpdate == false for prerelease, got %+v", info)
	}

	// Same version means no update.
	payload["prerelease"] = false
	payload["tag_name"] = "v0.1.0"
	info, err = u.Check(context.Background())
	if err != nil {
		t.Fatalf("Check(same) error = %v", err)
	}
	if info.HasUpdate {
		t.Fatalf("expected HasUpdate == false for same version, got %+v", info)
	}
}

func TestCheckEnforcesHTTPSOnURLRedirectsAndAssets(t *testing.T) {
	httpSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{}`))
	}))
	defer httpSrv.Close()

	mode := "redirect"
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch mode {
		case "redirect":
			http.Redirect(w, r, httpSrv.URL+"/latest", http.StatusFound)
		case "insecure-asset":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"tag_name": "v0.2.0",
				"assets": []map[string]any{
					{"name": "Rainstaller.exe", "browser_download_url": httpSrv.URL + "/Rainstaller.exe"},
					{"name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256"},
				},
			})
		case "insecure-html-url":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"tag_name": "v0.2.0",
				"html_url": "javascript:alert(1)",
				"assets": []map[string]any{
					{"name": "Rainstaller.exe", "browser_download_url": "https://example.com/Rainstaller.exe"},
					{"name": "Rainstaller.exe.sha256", "browser_download_url": "https://example.com/Rainstaller.exe.sha256"},
				},
			})
		}
	}))
	defer tlsSrv.Close()

	uHTTP := New(httpSrv.Client(), httpSrv.URL+"/latest", "0.1.0", config.UserAgent, nil)
	_, err := uHTTP.Check(context.Background())
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("http apiURL err = %v, want %s", err, errs.CodeValidation)
	}

	u := New(tlsSrv.Client(), tlsSrv.URL+"/latest", "0.1.0", config.UserAgent, nil)
	_, err = u.Check(context.Background())
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("redirect downgrade err = %v, want %s", err, errs.CodeValidation)
	}

	mode = "insecure-asset"
	_, err = u.Check(context.Background())
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("insecure asset URL err = %v, want %s", err, errs.CodeValidation)
	}

	mode = "insecure-html-url"
	_, err = u.Check(context.Background())
	if appErr, ok := errs.As(err); !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("insecure html_url err = %v, want %s", err, errs.CodeValidation)
	}
}

func TestGenerateSwapScript(t *testing.T) {
	target := `C:\Program Files\Rainstaller\Rainstaller.exe`
	staged := `C:\Users\alice\AppData\Local\Temp\rainstaller-update\Rainstaller.exe`
	script := GenerateSwapScript(4321, target, staged)

	if !strings.HasPrefix(script, "@echo off\r\nchcp 65001 >nul\r\n") {
		t.Errorf("swap script must emit chcp 65001 >nul right after @echo off:\n%s", script)
	}
	for _, want := range []string{
		`tasklist /FI "PID eq 4321"`,
		fmt.Sprintf(`move /Y "%s" "%s"`, staged, target),
		fmt.Sprintf(`start "" "%s"`, target),
		`%~f0`,
		"\r\n",
	} {
		if !strings.Contains(script, want) {
			t.Errorf("swap script missing %q:\n%s", want, script)
		}
	}

	nonASCIITarget := `C:\Users\日本語\Games\Café\Rainstaller.exe`
	nonASCIIStaged := `C:\Users\日本語\AppData\Local\Temp\rainstaller\Rainstaller.exe`
	nonASCIIScript := GenerateSwapScript(99, nonASCIITarget, nonASCIIStaged)
	if !strings.HasPrefix(nonASCIIScript, "@echo off\r\nchcp 65001 >nul\r\n") {
		t.Errorf("non-ASCII swap script missing chcp 65001 >nul:\n%s", nonASCIIScript)
	}
	if !strings.Contains(nonASCIIScript, fmt.Sprintf(`move /Y "%s" "%s"`, nonASCIIStaged, nonASCIITarget)) {
		t.Errorf("non-ASCII paths did not round-trip intact:\n%s", nonASCIIScript)
	}
	if !strings.Contains(nonASCIIScript, fmt.Sprintf(`start "" "%s"`, nonASCIITarget)) {
		t.Errorf("non-ASCII target did not round-trip in start command:\n%s", nonASCIIScript)
	}
}

func TestApplyVerifiesSHA256AndGeneratesSwapScript(t *testing.T) {
	exePayload := bytes.Repeat([]byte("MZ-rainstaller-v0.2.0-binary\n"), 512)
	sum := sha256.Sum256(exePayload)
	validHex := hex.EncodeToString(sum[:])

	shaBody := validHex + "  Rainstaller.exe\n"
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/Rainstaller.exe":
			_, _ = w.Write(exePayload)
		case "/Rainstaller.exe.sha256":
			_, _ = w.Write([]byte(shaBody))
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	targetExe := filepath.Join(t.TempDir(), "Rainstaller.exe")

	var launchedScript string
	var progressEvents []download.Progress
	u := New(srv.Client(), srv.URL+"/latest", "0.1.0", config.UserAgent, func(scriptPath string) error {
		launchedScript = scriptPath
		return nil
	})

	scriptPath, err := u.Apply(
		context.Background(),
		srv.URL+"/Rainstaller.exe",
		srv.URL+"/Rainstaller.exe.sha256",
		targetExe,
		func(p download.Progress) { progressEvents = append(progressEvents, p) },
	)
	if err != nil {
		t.Fatalf("Apply() error = %v", err)
	}
	if launchedScript == "" || launchedScript != scriptPath {
		t.Fatalf("launchedScript = %q, scriptPath = %q", launchedScript, scriptPath)
	}
	t.Cleanup(func() { _ = os.RemoveAll(filepath.Dir(scriptPath)) })

	scriptBytes, err := os.ReadFile(scriptPath)
	if err != nil {
		t.Fatalf("read generated script: %v", err)
	}
	scriptText := string(scriptBytes)
	stagedExe := filepath.Join(filepath.Dir(scriptPath), "Rainstaller.exe")
	if !strings.Contains(scriptText, fmt.Sprintf(`PID eq %d`, os.Getpid())) {
		t.Fatalf("script missing current PID %d:\n%s", os.Getpid(), scriptText)
	}
	if !strings.Contains(scriptText, targetExe) || !strings.Contains(scriptText, stagedExe) {
		t.Fatalf("script missing target or staged exe:\n%s", scriptText)
	}
	if !strings.Contains(scriptText, fmt.Sprintf(`start "" "%s"`, targetExe)) {
		t.Fatalf("script missing relaunch command:\n%s", scriptText)
	}
	gotExe, err := os.ReadFile(stagedExe)
	if err != nil {
		t.Fatalf("read staged exe: %v", err)
	}
	if !bytes.Equal(gotExe, exePayload) {
		t.Fatal("staged exe bytes mismatch")
	}
	if len(progressEvents) == 0 || progressEvents[len(progressEvents)-1].Percent != 100 {
		t.Fatalf("expected final 100%% progress event, got %+v", progressEvents)
	}

	// Wrong SHA-256 must fail with ERR_SHA256_MISMATCH, never call launchFn, and clean up staged file.
	shaBody = strings.Repeat("0", 64) + "  Rainstaller.exe\n"
	called := false
	uBad := New(srv.Client(), srv.URL+"/latest", "0.1.0", config.UserAgent, func(string) error {
		called = true
		return nil
	})
	_, err = uBad.Apply(context.Background(), srv.URL+"/Rainstaller.exe", srv.URL+"/Rainstaller.exe.sha256", targetExe, nil)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeSHA256Mismatch {
		t.Fatalf("mismatch err = %v, want %s", err, errs.CodeSHA256Mismatch)
	}
	if called {
		t.Fatal("launchFn must not be called on SHA-256 mismatch")
	}

	// Invalid/empty .sha256 must fail with validation error.
	shaBody = "not-a-valid-checksum\n"
	_, err = uBad.Apply(context.Background(), srv.URL+"/Rainstaller.exe", srv.URL+"/Rainstaller.exe.sha256", targetExe, nil)
	appErr, ok = errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("invalid checksum err = %v, want %s", err, errs.CodeValidation)
	}

	shaBody = "   \n"
	_, err = uBad.Apply(context.Background(), srv.URL+"/Rainstaller.exe", srv.URL+"/Rainstaller.exe.sha256", targetExe, nil)
	appErr, ok = errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("empty checksum err = %v, want %s", err, errs.CodeValidation)
	}

	// Launch failure must propagate and remove staging dir.
	shaBody = strings.ToUpper(validHex)
	var failedScript string
	uLaunchErr := New(srv.Client(), srv.URL+"/latest", "0.1.0", config.UserAgent, func(script string) error {
		failedScript = script
		return errors.New("boom")
	})
	_, err = uLaunchErr.Apply(context.Background(), srv.URL+"/Rainstaller.exe", srv.URL+"/Rainstaller.exe.sha256", targetExe, nil)
	if err == nil {
		t.Fatal("expected error when launchFn fails")
	}
	if _, statErr := os.Stat(filepath.Dir(failedScript)); !os.IsNotExist(statErr) {
		t.Fatalf("expected staging dir removed on launch error, stat err = %v", statErr)
	}
}

func TestApplyEnforcesHTTPSAndValidTargetPath(t *testing.T) {
	httpSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("insecure"))
	}))
	defer httpSrv.Close()

	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, httpSrv.URL+"/downgraded", http.StatusFound)
	}))
	defer tlsSrv.Close()

	called := false
	u := New(tlsSrv.Client(), tlsSrv.URL+"/latest", "0.1.0", config.UserAgent, func(string) error {
		called = true
		return nil
	})
	targetExe := filepath.Join(t.TempDir(), "Rainstaller.exe")

	cases := []struct {
		name      string
		exeURL    string
		shaURL    string
		targetExe string
	}{
		{"http exeURL", httpSrv.URL + "/Rainstaller.exe", tlsSrv.URL + "/sha", targetExe},
		{"http sha256URL", tlsSrv.URL + "/exe", httpSrv.URL + "/Rainstaller.exe.sha256", targetExe},
		{"redirect downgrade sha256URL", tlsSrv.URL + "/exe", tlsSrv.URL + "/redirect-sha", targetExe},
		{"empty targetExe", tlsSrv.URL + "/exe", tlsSrv.URL + "/sha", "   "},
		{"relative targetExe", tlsSrv.URL + "/exe", tlsSrv.URL + "/sha", "Rainstaller.exe"},
		{"newline in targetExe", tlsSrv.URL + "/exe", tlsSrv.URL + "/sha", "C:\\bad\npath\\Rainstaller.exe"},
	}

	for _, tc := range cases {
		_, err := u.Apply(context.Background(), tc.exeURL, tc.shaURL, tc.targetExe, nil)
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation {
			t.Errorf("%s: err = %v, want *errs.AppError with %s", tc.name, err, errs.CodeValidation)
		}
	}
	if called {
		t.Fatal("launchFn must not be called on validation failures")
	}
}

func TestDefaultClientHasNoWholeBodyTimeout(t *testing.T) {
	u := New(nil, "", "", "", nil)
	if u.httpClient.Timeout != 0 {
		t.Fatalf("default httpClient.Timeout = %v, want 0 so large .exe downloads are not aborted", u.httpClient.Timeout)
	}
}
