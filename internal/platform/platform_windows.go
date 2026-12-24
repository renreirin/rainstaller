//go:build windows

package platform

import (
	"fmt"
	"os/exec"
	"path/filepath"
	"syscall"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

func openFolderOS(path string) error {
	clean := filepath.Clean(filepath.FromSlash(path))
	if err := exec.Command("explorer.exe", clean).Start(); err != nil {
		return fmt.Errorf("platform: open folder %q: %w", clean, err)
	}
	return nil
}

func readSteamRegistryPathOS() (string, error) {
	k, err := registry.OpenKey(registry.CURRENT_USER, `Software\Valve\Steam`, registry.QUERY_VALUE)
	if err != nil {
		return "", fmt.Errorf("platform: open steam registry key: %w", err)
	}
	defer k.Close()

	val, _, err := k.GetStringValue("SteamPath")
	if err != nil {
		return "", fmt.Errorf("platform: read SteamPath: %w", err)
	}
	return val, nil
}

func launchSwapScriptOS(scriptPath string) error {
	cmd := exec.Command("cmd.exe", "/C", scriptPath)
	cmd.SysProcAttr = &syscall.SysProcAttr{
		HideWindow:    true,
		CreationFlags: windows.CREATE_NO_WINDOW,
	}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("platform: launch swap script: %w", err)
	}
	return nil
}
