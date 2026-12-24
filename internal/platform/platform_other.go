//go:build !windows

package platform

import "errors"

var errUnsupported = errors.New("platform: unsupported OS")

func openFolderOS(string) error              { return errUnsupported }
func readSteamRegistryPathOS() (string, error) { return "", errUnsupported }
func launchSwapScriptOS(string) error        { return errUnsupported }
