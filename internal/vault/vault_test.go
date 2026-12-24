package vault

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/renreirin/Rainstaller/internal/catalog"
	"github.com/renreirin/Rainstaller/internal/errs"
)

type zipEntrySpec struct {
	name string
	body []byte
	mode os.FileMode
}

func writeZip(t *testing.T, entries []zipEntrySpec) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "archive.zip")
	f, err := os.Create(path)
	if err != nil {
		t.Fatalf("create zip: %v", err)
	}
	zw := zip.NewWriter(f)
	for _, e := range entries {
		hdr := &zip.FileHeader{
			Name:   e.name,
			Method: zip.Deflate,
		}
		if e.mode != 0 {
			hdr.SetMode(e.mode)
		}
		w, err := zw.CreateHeader(hdr)
		if err != nil {
			t.Fatalf("create header %q: %v", e.name, err)
		}
		if len(e.body) > 0 {
			if _, err := w.Write(e.body); err != nil {
				t.Fatalf("write body %q: %v", e.name, err)
			}
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip writer: %v", err)
	}
	if err := f.Close(); err != nil {
		t.Fatalf("close zip file: %v", err)
	}
	return path
}

func sha256Hex(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:])
}

func TestStageArchiveStripPrefixFilterAndPreservePaths(t *testing.T) {
	zipPath := writeZip(t, []zipEntrySpec{
		{name: "manifest.json", body: []byte(`{"name":"pack"}`)},
		{name: "README.md", body: []byte("# Pack")},
		{name: "icon.png", body: []byte("png")},
		{name: "BepInExPack_GTFO/doorstop_config.ini", body: []byte("enabled=true")},
		{name: "BepInExPack_GTFO/BepInEx/config/Core.cfg", body: []byte("[Logging]")},
		{name: "BepInExPack_GTFO/BepInEx/core/BepInEx.dll", body: []byte("dll-bytes")},
	})

	v := New(t.TempDir(), ExtractLimits{})
	staged, err := v.StageArchive("gtfo", "bepinex", "1.0.0", zipPath, catalog.ModInstall{
		Type:          "archive",
		StripPrefix:   "BepInExPack_GTFO",
		PreservePaths: []string{"doorstop_config.ini"},
	})
	if err != nil {
		t.Fatalf("StageArchive() error = %v", err)
	}
	if len(staged) != 3 {
		t.Fatalf("len(staged) = %d, want 3: %+v", len(staged), staged)
	}

	byPath := make(map[string]StagedFile, len(staged))
	for _, s := range staged {
		byPath[s.RelPath] = s
	}

	doorstop, ok := byPath["doorstop_config.ini"]
	if !ok || !doorstop.Preserve {
		t.Fatalf("expected doorstop_config.ini with Preserve=true, got %+v", doorstop)
	}
	coreCfg, ok := byPath["BepInEx/config/Core.cfg"]
	if !ok || !coreCfg.Preserve {
		t.Fatalf("expected BepInEx/config/Core.cfg with Preserve=true, got %+v", coreCfg)
	}
	coreDLL, ok := byPath["BepInEx/core/BepInEx.dll"]
	if !ok || coreDLL.Preserve {
		t.Fatalf("expected BepInEx/core/BepInEx.dll with Preserve=false, got %+v", coreDLL)
	}
	if coreDLL.SHA256 != sha256Hex([]byte("dll-bytes")) || coreDLL.Size != int64(len("dll-bytes")) {
		t.Fatalf("unexpected coreDLL metadata: %+v", coreDLL)
	}

	// Verify metadata files were filtered out and not written to disk.
	vdir := v.ModVersionDir("gtfo", "bepinex", "1.0.0")
	for _, ignored := range []string{"manifest.json", "README.md", "icon.png"} {
		if _, err := os.Stat(filepath.Join(vdir, ignored)); !os.IsNotExist(err) {
			t.Fatalf("expected %s to be ignored, stat err = %v", ignored, err)
		}
	}
}

func TestMatchGlobCaseInsensitiveAndMixedSlashes(t *testing.T) {
	cases := []struct {
		pattern string
		relPath string
		want    bool
	}{
		{"BepInEx/config/**", `bepinex\Config\Sub\Mod.cfg`, true},
		{"BepInEx/config/**", "BepInEx/config/Core.cfg", true},
		{"BepInEx/config/**", "BepInEx/core/BepInEx.dll", false},
		{"doorstop_config.ini", "DOORSTOP_CONFIG.INI", true},
		{"*.md", "README.md", true},
		{"*.md", "docs/README.md", false},
		{"**/*.md", "README.md", true},
		{"**/*.md", `docs\sub\README.md`, true},
		{"a/**/b/*.cfg", "a/b/x.cfg", true},
		{"a/**/b/*.cfg", `a\x\y\b\Z.CFG`, true},
	}
	for _, tc := range cases {
		if got := MatchGlob(tc.pattern, tc.relPath); got != tc.want {
			t.Errorf("MatchGlob(%q, %q) = %v, want %v", tc.pattern, tc.relPath, got, tc.want)
		}
	}

	if got, err := NormalizeRelPath(`BepInEx\Config\Mod.cfg`); err != nil || got != "BepInEx/Config/Mod.cfg" {
		t.Fatalf("NormalizeRelPath valid = (%q, %v)", got, err)
	}
	for _, bad := range []string{
		"", "   ", "/abs.dll", `\abs.dll`, "C:/evil.dll", `C:\evil.dll`,
		"../evil.dll", `..\evil.dll`, "a/../b", `a\..\b`, "a//b", "a/",
		"BepInEx/plugins/mod.dll:stream", "BepInEx/plugins/foo.dll.", "BepInEx/plugins/foo.dll ",
		"BepInEx/CON", "BepInEx/nul.txt", "COM1.dll",
	} {
		if got, err := NormalizeRelPath(bad); err == nil {
			t.Errorf("NormalizeRelPath(%q) = %q, want error", bad, got)
		}
	}
}

func TestStageArchiveRejectsZipSlipBackslashAndSymlinks(t *testing.T) {
	attacks := []struct {
		name  string
		entry zipEntrySpec
	}{
		{"dotdot slash", zipEntrySpec{name: "../evil.dll", body: []byte("x")}},
		{"dotdot backslash", zipEntrySpec{name: `..\evil.dll`, body: []byte("x")}},
		{"drive letter", zipEntrySpec{name: "C:/evil.dll", body: []byte("x")}},
		{"symlink", zipEntrySpec{name: "BepInEx/plugins/link.dll", body: []byte("target"), mode: os.ModeSymlink | 0o777}},
	}

	for _, tc := range attacks {
		t.Run(tc.name, func(t *testing.T) {
			zipPath := writeZip(t, []zipEntrySpec{tc.entry})
			v := New(t.TempDir(), ExtractLimits{})
			_, err := v.StageArchive("gtfo", "evil", "1.0.0", zipPath, catalog.ModInstall{Type: "archive"})
			appErr, ok := errs.As(err)
			if !ok || appErr.Code != errs.CodeValidation {
				t.Fatalf("StageArchive(%s) err = %v, want *errs.AppError %s", tc.name, err, errs.CodeValidation)
			}
			vdir := v.ModVersionDir("gtfo", "evil", "1.0.0")
			if _, err := os.Stat(vdir); !os.IsNotExist(err) {
				t.Fatalf("expected version dir absent after rejection, stat err = %v", err)
			}
		})
	}
}

func spoofZipUncompressedSizes(t *testing.T, zipPath string, spoofed uint32) {
	t.Helper()
	data, err := os.ReadFile(zipPath)
	if err != nil {
		t.Fatalf("read zip for spoof: %v", err)
	}
	// Patch Local File Header (PK\x03\x04) uncompressed size at offset +22.
	for i := 0; i+30 <= len(data); i++ {
		if bytes.Equal(data[i:i+4], []byte{0x50, 0x4b, 0x03, 0x04}) {
			binary.LittleEndian.PutUint32(data[i+22:i+26], spoofed)
		}
		// Patch Central Directory Header (PK\x01\x02) uncompressed size at offset +24.
		if i+46 <= len(data) && bytes.Equal(data[i:i+4], []byte{0x50, 0x4b, 0x01, 0x02}) {
			binary.LittleEndian.PutUint32(data[i+24:i+28], spoofed)
		}
	}
	if err := os.WriteFile(zipPath, data, 0o644); err != nil {
		t.Fatalf("write spoofed zip: %v", err)
	}
}

func TestStageArchiveEnforcesEntryFileAndTotalCapsOnActualBytes(t *testing.T) {
	limits := ExtractLimits{
		MaxFiles:     2,
		MaxFileSize:  100,
		MaxTotalSize: 150,
	}

	t.Run("too many entries", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "a.txt", body: []byte("a")},
			{name: "b.txt", body: []byte("b")},
			{name: "c.txt", body: []byte("c")},
		})
		v := New(t.TempDir(), limits)
		if _, err := v.StageArchive("gtfo", "many", "1.0.0", zipPath, catalog.ModInstall{Type: "archive"}); err == nil {
			t.Fatal("expected error for >MaxFiles")
		}
	})

	t.Run("single file exceeds MaxFileSize", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "big.bin", body: bytes.Repeat([]byte("A"), 120)},
		})
		v := New(t.TempDir(), limits)
		_, err := v.StageArchive("gtfo", "big", "1.0.0", zipPath, catalog.ModInstall{Type: "archive"})
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation || !strings.Contains(appErr.Message, "maximum file size") {
			t.Fatalf("err = %v, want %s mentioning maximum file size", err, errs.CodeValidation)
		}
		if _, err := os.Stat(v.ModVersionDir("gtfo", "big", "1.0.0")); !os.IsNotExist(err) {
			t.Fatalf("expected version dir absent, stat err = %v", err)
		}
	})

	t.Run("total bytes exceed MaxTotalSize", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "one.bin", body: bytes.Repeat([]byte("B"), 80)},
			{name: "two.bin", body: bytes.Repeat([]byte("C"), 80)},
		})
		v := New(t.TempDir(), limits)
		_, err := v.StageArchive("gtfo", "total", "1.0.0", zipPath, catalog.ModInstall{Type: "archive"})
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation || !strings.Contains(appErr.Message, "maximum total size") {
			t.Fatalf("err = %v, want %s mentioning maximum total size", err, errs.CodeValidation)
		}
		if _, err := os.Stat(v.ModVersionDir("gtfo", "total", "1.0.0")); !os.IsNotExist(err) {
			t.Fatalf("expected version dir absent, stat err = %v", err)
		}
	})

	t.Run("spoofed header smaller than actual payload rejected", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "spoof.bin", body: bytes.Repeat([]byte("D"), 120)},
		})
		spoofZipUncompressedSizes(t, zipPath, 10)
		v := New(t.TempDir(), limits)
		_, err := v.StageArchive("gtfo", "spoof", "1.0.0", zipPath, catalog.ModInstall{Type: "archive"})
		appErr, ok := errs.As(err)
		if !ok || appErr.Code != errs.CodeValidation {
			t.Fatalf("err = %v, want %s", err, errs.CodeValidation)
		}
		if _, err := os.Stat(v.ModVersionDir("gtfo", "spoof", "1.0.0")); !os.IsNotExist(err) {
			t.Fatalf("expected version dir absent, stat err = %v", err)
		}
	})
}

func TestStageFileTargetDirAndTargetName(t *testing.T) {
	src := filepath.Join(t.TempDir(), "BetterHUD.dll")
	content := []byte("fake-betterhud-dll")
	if err := os.WriteFile(src, content, 0o644); err != nil {
		t.Fatalf("write src: %v", err)
	}

	v := New(t.TempDir(), ExtractLimits{})
	stagedDefault, err := v.StageFile("gtfo", "betterhud", "1.0.0", src, catalog.ModInstall{
		Type:      "file",
		TargetDir: "BepInEx/plugins/BetterHUD",
	}, "BetterHUD.dll")
	if err != nil {
		t.Fatalf("StageFile default error = %v", err)
	}
	if len(stagedDefault) != 1 || stagedDefault[0].RelPath != "BepInEx/plugins/BetterHUD/BetterHUD.dll" {
		t.Fatalf("unexpected stagedDefault: %+v", stagedDefault)
	}
	if stagedDefault[0].SHA256 != sha256Hex(content) || stagedDefault[0].Size != int64(len(content)) || stagedDefault[0].Preserve {
		t.Fatalf("unexpected stagedDefault metadata: %+v", stagedDefault[0])
	}

	stagedNamed, err := v.StageFile("gtfo", "betterhud", "1.1.0", src, catalog.ModInstall{
		Type:       "file",
		TargetDir:  "BepInEx/plugins/BetterHUD",
		TargetName: "BetterHUD_Custom.dll",
	}, "BetterHUD.dll")
	if err != nil {
		t.Fatalf("StageFile targetName error = %v", err)
	}
	if len(stagedNamed) != 1 || stagedNamed[0].RelPath != "BepInEx/plugins/BetterHUD/BetterHUD_Custom.dll" {
		t.Fatalf("unexpected stagedNamed: %+v", stagedNamed)
	}
	gotBytes, err := os.ReadFile(filepath.Join(v.ModVersionDir("gtfo", "betterhud", "1.1.0"), filepath.FromSlash(stagedNamed[0].RelPath)))
	if err != nil {
		t.Fatalf("read staged file: %v", err)
	}
	if !bytes.Equal(gotBytes, content) {
		t.Fatal("staged file content mismatch")
	}

	if err := v.RemoveVersion("gtfo", "betterhud", "1.0.0"); err != nil {
		t.Fatalf("RemoveVersion error = %v", err)
	}
	if _, err := os.Stat(v.ModVersionDir("gtfo", "betterhud", "1.0.0")); !os.IsNotExist(err) {
		t.Fatalf("expected version 1.0.0 removed, stat err = %v", err)
	}
	if err := v.RemoveMod("gtfo", "betterhud"); err != nil {
		t.Fatalf("RemoveMod error = %v", err)
	}
	if _, err := os.Stat(v.ModDir("gtfo", "betterhud")); !os.IsNotExist(err) {
		t.Fatalf("expected mod dir removed, stat err = %v", err)
	}
}

func TestStageArchiveIgnoresThunderstoreRootMetadataAndAppliesExclude(t *testing.T) {
	t.Run("ignores root metadata case-insensitively and preserves nested files", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "MANIFEST.JSON", body: []byte(`{"name":"PacksHelper"}`)},
			{name: "Icon.PNG", body: []byte("png")},
			{name: "README.md", body: []byte("# PacksHelper")},
			{name: "ChangeLog.MD", body: []byte("## 3.1.4")},
			{name: "LICENSE", body: []byte("MIT")},
			{name: "License.md", body: []byte("MIT")},
			{name: "LICENSE.txt", body: []byte("MIT")},
			{name: "Localia.PacksHelper.dll", body: []byte("dll-bytes")},
			{name: "assets/icon.png", body: []byte("nested-icon")},
			{name: "assets/manifest.json", body: []byte(`{"nested":true}`)},
		})

		v := New(t.TempDir(), ExtractLimits{})
		staged, err := v.StageArchive("gtfo", "gtfo-packs-helper", "3.1.4", zipPath, catalog.ModInstall{
			Type:      "archive",
			TargetDir: "BepInEx/plugins",
		})
		if err != nil {
			t.Fatalf("StageArchive() error = %v", err)
		}

		want := []string{
			"BepInEx/plugins/Localia.PacksHelper.dll",
			"BepInEx/plugins/assets/icon.png",
			"BepInEx/plugins/assets/manifest.json",
		}
		if len(staged) != len(want) {
			t.Fatalf("len(staged) = %d, want %d: %+v", len(staged), len(want), staged)
		}
		for i, w := range want {
			if staged[i].RelPath != w {
				t.Errorf("staged[%d].RelPath = %q, want %q", i, staged[i].RelPath, w)
			}
		}

		vdir := v.ModVersionDir("gtfo", "gtfo-packs-helper", "3.1.4")
		for _, ignored := range []string{"MANIFEST.JSON", "Icon.PNG", "README.md", "ChangeLog.MD", "LICENSE", "License.md", "LICENSE.txt"} {
			if _, err := os.Stat(filepath.Join(vdir, "BepInEx", "plugins", ignored)); !os.IsNotExist(err) {
				t.Errorf("expected %s to be excluded from disk, stat err = %v", ignored, err)
			}
		}
	})

	t.Run("ignores root metadata after stripPrefix", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "manifest.json", body: []byte(`{"root":true}`)},
			{name: "PackRoot/README.md", body: []byte("# Pack")},
			{name: "PackRoot/manifest.json", body: []byte(`{"inner":true}`)},
			{name: "PackRoot/Mod.dll", body: []byte("dll")},
		})

		v := New(t.TempDir(), ExtractLimits{})
		staged, err := v.StageArchive("gtfo", "wrapped", "1.0.0", zipPath, catalog.ModInstall{
			Type:        "archive",
			TargetDir:   "BepInEx/plugins",
			StripPrefix: "PackRoot",
		})
		if err != nil {
			t.Fatalf("StageArchive() error = %v", err)
		}
		if len(staged) != 1 || staged[0].RelPath != "BepInEx/plugins/Mod.dll" {
			t.Fatalf("staged = %+v, want only BepInEx/plugins/Mod.dll", staged)
		}
	})

	t.Run("applies custom install.exclude globs", func(t *testing.T) {
		zipPath := writeZip(t, []zipEntrySpec{
			{name: "icon.png", body: []byte("png")},
			{name: "manifest.json", body: []byte(`{}`)},
			{name: "README.md", body: []byte("# Doc")},
			{name: "Localia.PacksHelper.dll", body: []byte("dll")},
			{name: "Localia.PacksHelper.pdb", body: []byte("pdb")},
			{name: "docs/guide.txt", body: []byte("guide")},
			{name: "extra.txt", body: []byte("extra")},
		})

		v := New(t.TempDir(), ExtractLimits{})
		staged, err := v.StageArchive("gtfo", "gtfo-packs-helper", "3.1.4", zipPath, catalog.ModInstall{
			Type:      "archive",
			TargetDir: "BepInEx/plugins",
			Exclude:   []string{"*.pdb", "docs/**", "BepInEx/plugins/extra.txt"},
		})
		if err != nil {
			t.Fatalf("StageArchive() error = %v", err)
		}
		if len(staged) != 1 || staged[0].RelPath != "BepInEx/plugins/Localia.PacksHelper.dll" {
			t.Fatalf("staged = %+v, want only BepInEx/plugins/Localia.PacksHelper.dll", staged)
		}
	})
}
