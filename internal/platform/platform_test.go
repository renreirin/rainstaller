package platform

import (
	"os"
	"path/filepath"
	"testing"
)

func TestOpenFolderRejectsEmptyPath(t *testing.T) {
	if err := OpenFolder(""); err == nil {
		t.Fatal("expected error for empty path")
	}
	if err := OpenFolder("   "); err == nil {
		t.Fatal("expected error for whitespace path")
	}
}

func TestOpenFolderRejectsMissingAndFilePath(t *testing.T) {
	missing := filepath.Join(t.TempDir(), "does-not-exist")
	if err := OpenFolder(missing); err == nil {
		t.Fatal("expected error for non-existent path")
	}

	filePath := filepath.Join(t.TempDir(), "file.txt")
	if err := os.WriteFile(filePath, []byte("x"), 0o644); err != nil {
		t.Fatalf("seed file: %v", err)
	}
	if err := OpenFolder(filePath); err == nil {
		t.Fatal("expected error for file path instead of directory")
	}
}

func TestLaunchSwapScriptRejectsEmptyPath(t *testing.T) {
	if err := LaunchSwapScript(""); err == nil {
		t.Fatal("expected error for empty script path")
	}
}
