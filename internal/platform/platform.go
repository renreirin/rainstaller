package platform

import (
	"errors"
	"fmt"
	"os"
	"strings"
)

// OpenFolder validates that path is an existing directory and opens it in the OS file manager.
func OpenFolder(path string) error {
	if strings.TrimSpace(path) == "" {
		return errors.New("platform: folder path is empty")
	}
	info, err := os.Stat(path)
	if err != nil {
		return fmt.Errorf("platform: stat folder %q: %w", path, err)
	}
	if !info.IsDir() {
		return fmt.Errorf("platform: %q is not a directory", path)
	}
	return openFolderOS(path)
}

// ReadSteamRegistryPath returns the Steam installation path from the OS registry.
func ReadSteamRegistryPath() (string, error) {
	return readSteamRegistryPathOS()
}

// LaunchSwapScript starts the self-update swap script detached without waiting for exit.
func LaunchSwapScript(scriptPath string) error {
	if strings.TrimSpace(scriptPath) == "" {
		return errors.New("platform: swap script path is empty")
	}
	return launchSwapScriptOS(scriptPath)
}
