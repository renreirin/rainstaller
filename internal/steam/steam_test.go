package steam_test

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/steam"
)

func TestParseVDFModernLibraryFoldersAndACF(t *testing.T) {
	vdf := `// Steam library folders config
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"123456"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary" // secondary drive
		"apps"
		{
			"493520"		"987654"
		}
	}
}
`
	root, err := steam.ParseVDF(strings.NewReader(vdf))
	if err != nil {
		t.Fatalf("ParseVDF(libraryfolders) unexpected error: %v", err)
	}

	p0, ok := root.Get("libraryfolders", "0", "path")
	if !ok || p0.Value != `C:\Program Files (x86)\Steam` {
		t.Fatalf("expected library 0 path, got (%q, %v)", valueOrEmpty(p0), ok)
	}

	p1, ok := root.Get("LibraryFolders", "1", "PATH")
	if !ok || p1.Value != `D:\SteamLibrary` {
		t.Fatalf("expected case-insensitive library 1 path, got (%q, %v)", valueOrEmpty(p1), ok)
	}

	acf := `"AppState"
{
	"appid"		"493520"
	"Universe"		"1"
	"name"		"GTFO"
	"installdir"		"GTFO"
	"UserConfig"
	{
		"language"		"english"
	}
}
`
	acfNode, err := steam.ParseVDF(strings.NewReader(acf))
	if err != nil {
		t.Fatalf("ParseVDF(acf) unexpected error: %v", err)
	}

	installDir, ok := acfNode.Get("AppState", "installdir")
	if !ok || installDir.Value != "GTFO" {
		t.Fatalf("expected AppState.installdir == GTFO, got (%q, %v)", valueOrEmpty(installDir), ok)
	}
}

func TestParseVDFEscapesAndErrors(t *testing.T) {
	vdf := `"Root"
{
	"quote" "hello \"world\" // not a comment"
	"slash" "C:\\Games\\Test"
}
`
	node, err := steam.ParseVDF(strings.NewReader(vdf))
	if err != nil {
		t.Fatalf("ParseVDF unexpected error: %v", err)
	}

	q, ok := node.Get("Root", "quote")
	if !ok || q.Value != `hello "world" // not a comment` {
		t.Fatalf("unexpected quote value: (%q, %v)", valueOrEmpty(q), ok)
	}

	s, ok := node.Get("Root", "slash")
	if !ok || s.Value != `C:\Games\Test` {
		t.Fatalf("unexpected slash value: (%q, %v)", valueOrEmpty(s), ok)
	}

	for _, bad := range []string{
		`"unterminated`,
		`"Root" { "a" "b"`,
		`"Root" }`,
		`"Root" { "a" }`,
	} {
		if _, err := steam.ParseVDF(strings.NewReader(bad)); err == nil {
			t.Errorf("expected error for malformed VDF %q, got nil", bad)
		}
	}
}

func TestDetectGameAcrossSecondaryLibraryViaACF(t *testing.T) {
	tmp := t.TempDir()
	primary := filepath.Join(tmp, "Steam")
	secondary := filepath.Join(tmp, "DriveD", "SteamLibrary")

	writeTestFile(t, filepath.Join(primary, "steamapps", "libraryfolders.vdf"), `"libraryfolders"
{
	"0"
	{
		"path"		"`+escapeVDFPath(primary)+`"
	}
	"1"
	{
		"path"		"`+escapeVDFPath(secondary)+`"
	}
}
`)
	writeTestFile(t, filepath.Join(secondary, "steamapps", "appmanifest_3241660.acf"), `"AppState"
{
	"appid"		"3241660"
	"installdir"		"REPO"
}
`)
	gameDir := filepath.Join(secondary, "steamapps", "common", "REPO")
	writeTestFile(t, filepath.Join(gameDir, "REPO.exe"), "binary")

	det := steam.NewDetector(func() (string, error) { return primary, nil })
	res, err := det.DetectGame(catalog.GameDetect{
		SteamAppID:      3241660,
		SteamFolderName: "REPO",
		Executable:      "REPO.exe",
	})
	if err != nil {
		t.Fatalf("DetectGame unexpected error: %v", err)
	}
	if !res.Verified || res.Source != "appmanifest" || res.Path != gameDir {
		t.Fatalf("unexpected DetectResult: %+v (want Path=%q Verified=true Source=appmanifest)", res, gameDir)
	}
}

func TestDetectGameFolderFallbackAndMissingExe(t *testing.T) {
	tmp := t.TempDir()
	primary := filepath.Join(tmp, "Steam")
	gameDir := filepath.Join(primary, "steamapps", "common", "Lethal Company")
	exePath := filepath.Join(gameDir, "Lethal Company.exe")
	writeTestFile(t, exePath, "binary")

	det := steam.NewDetector(func() (string, error) { return primary, nil })
	detectCfg := catalog.GameDetect{
		SteamAppID:      1966720,
		SteamFolderName: "Lethal Company",
		Executable:      "Lethal Company.exe",
	}

	res, err := det.DetectGame(detectCfg)
	if err != nil {
		t.Fatalf("DetectGame unexpected error: %v", err)
	}
	if !res.Verified || res.Source != "folder-fallback" || res.Path != gameDir {
		t.Fatalf("expected verified folder-fallback, got %+v", res)
	}

	if err := os.Remove(exePath); err != nil {
		t.Fatalf("remove exe: %v", err)
	}
	resNoExe, err := det.DetectGame(detectCfg)
	if err != nil {
		t.Fatalf("DetectGame without exe unexpected error: %v", err)
	}
	if resNoExe.Verified || resNoExe.Source != "folder-fallback" || resNoExe.Path != gameDir {
		t.Fatalf("expected unverified folder-fallback, got %+v", resNoExe)
	}
}

func TestDetectGameLegacyLibraryFoldersFormat(t *testing.T) {
	tmp := t.TempDir()
	primary := filepath.Join(tmp, "Steam")
	legacyLib := filepath.Join(tmp, "DriveE", "Games", "Steam")

	writeTestFile(t, filepath.Join(primary, "steamapps", "libraryfolders.vdf"), `"LibraryFolders"
{
	"TimeNextStatsReport"		"1612345678"
	"ContentStatsID"		"-1234567890"
	"1"		"`+escapeVDFPath(legacyLib)+`"
}
`)
	gameDir := filepath.Join(legacyLib, "steamapps", "common", "GTFO")
	writeTestFile(t, filepath.Join(gameDir, "GTFO.exe"), "binary")

	det := steam.NewDetector(func() (string, error) { return primary, nil })
	roots, err := det.LibraryRoots()
	if err != nil {
		t.Fatalf("LibraryRoots unexpected error: %v", err)
	}
	if len(roots) != 2 || roots[0] != primary || roots[1] != legacyLib {
		t.Fatalf("unexpected LibraryRoots: %v (want [%q %q])", roots, primary, legacyLib)
	}

	res, err := det.DetectGame(catalog.GameDetect{
		SteamAppID:      493520,
		SteamFolderName: "GTFO",
		Executable:      "GTFO.exe",
	})
	if err != nil {
		t.Fatalf("DetectGame unexpected error: %v", err)
	}
	if !res.Verified || res.Source != "folder-fallback" || res.Path != gameDir {
		t.Fatalf("expected verified folder-fallback in legacy lib, got %+v", res)
	}
}

func TestVerifyFolderRejectsDirectoryAsExecutable(t *testing.T) {
	tmp := t.TempDir()
	if err := os.MkdirAll(filepath.Join(tmp, "Game.exe"), 0o755); err != nil {
		t.Fatalf("mkdir: %v", err)
	}

	det := steam.NewDetector(func() (string, error) { return tmp, nil })
	if det.VerifyFolder(tmp, "Game.exe") {
		t.Fatalf("VerifyFolder should return false when executable path is a directory")
	}
	if det.VerifyFolder(tmp, "") {
		t.Fatalf("VerifyFolder should return false for empty executable")
	}
}

func TestDetectGameNotFoundAndRootError(t *testing.T) {
	tmp := t.TempDir()
	det := steam.NewDetector(func() (string, error) { return tmp, nil })
	res, err := det.DetectGame(catalog.GameDetect{
		SteamAppID:      999999,
		SteamFolderName: "NoSuchGame",
		Executable:      "NoSuchGame.exe",
	})
	if err != nil {
		t.Fatalf("DetectGame unexpected error: %v", err)
	}
	if res.Verified || res.Source != "none" || res.Path != "" {
		t.Fatalf("expected none result, got %+v", res)
	}

	errDet := steam.NewDetector(func() (string, error) { return "", errors.New("registry unavailable") })
	if _, err := errDet.LibraryRoots(); err == nil {
		t.Fatalf("expected error from LibraryRoots when steamRootFn fails")
	}
}

func writeTestFile(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatalf("mkdir %s: %v", filepath.Dir(path), err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatalf("write %s: %v", path, err)
	}
}

func escapeVDFPath(p string) string {
	return strings.ReplaceAll(p, `\`, `\\`)
}

func valueOrEmpty(n *steam.Node) string {
	if n == nil {
		return ""
	}
	return n.Value
}
