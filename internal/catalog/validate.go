package catalog

import (
	"encoding/hex"
	"fmt"
	"net/url"
	"strings"

	"github.com/renreirin/Rainstaller/internal/errs"
)

// Validate checks catalog schema version, IDs, HTTPS URLs, optional SHA-256 digests,
// dependency references/acyclicity, and flags unknown install.type values as unsupported.
func Validate(c *Catalog) error {
	if c == nil {
		return errs.New(errs.CodeValidation, "Catalog is empty")
	}
	if c.SchemaVersion > SupportedSchemaVersion {
		return errs.New(
			errs.CodeSchemaUnsupported,
			"Please update Rainstaller to read this catalog",
			map[string]any{
				"schemaVersion":    c.SchemaVersion,
				"supportedVersion": SupportedSchemaVersion,
			},
		)
	}
	if c.SchemaVersion != SupportedSchemaVersion {
		return errs.New(
			errs.CodeValidation,
			fmt.Sprintf("Unsupported catalog schemaVersion %d (expected %d)", c.SchemaVersion, SupportedSchemaVersion),
		)
	}

	gameIDs := make(map[string]struct{}, len(c.Games))
	for _, g := range c.Games {
		if strings.TrimSpace(g.ID) == "" {
			return errs.New(errs.CodeValidation, "Game entry has an empty id")
		}
		if _, dup := gameIDs[g.ID]; dup {
			return errs.New(errs.CodeValidation, fmt.Sprintf("Duplicate game id %q", g.ID), map[string]any{"gameId": g.ID})
		}
		gameIDs[g.ID] = struct{}{}
	}

	modIndex := make(map[string]int, len(c.Mods))
	for i := range c.Mods {
		m := &c.Mods[i]
		if strings.TrimSpace(m.ID) == "" {
			return errs.New(errs.CodeValidation, "Mod entry has an empty id")
		}
		if _, dup := modIndex[m.ID]; dup {
			return errs.New(errs.CodeValidation, fmt.Sprintf("Duplicate mod id %q", m.ID), map[string]any{"modId": m.ID})
		}
		if _, ok := gameIDs[m.GameID]; !ok {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Mod %q references unknown gameId %q", m.ID, m.GameID),
				map[string]any{"modId": m.ID, "gameId": m.GameID},
			)
		}
		if strings.TrimSpace(m.Version) == "" {
			return errs.New(errs.CodeValidation, fmt.Sprintf("Mod %q has an empty version", m.ID), map[string]any{"modId": m.ID})
		}
		if _, err := validateHTTPSURL(m.Download.URL, fmt.Sprintf("Mod %q download.url", m.ID)); err != nil {
			return err
		}
		if m.Download.SHA256 != "" && !isValidSHA256Hex(m.Download.SHA256) {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Mod %q has invalid download.sha256 (expected 64 hex characters)", m.ID),
				map[string]any{"modId": m.ID},
			)
		}
		if strings.TrimSpace(m.Install.Type) == "" {
			return errs.New(errs.CodeValidation, fmt.Sprintf("Mod %q has an empty install.type", m.ID), map[string]any{"modId": m.ID})
		}
		switch m.Install.Type {
		case "file", "archive":
			m.UnsupportedStrategy = false
		default:
			m.UnsupportedStrategy = true
		}
		modIndex[m.ID] = i
	}

	for _, m := range c.Mods {
		for _, depID := range m.Requires {
			if depID == m.ID {
				return errs.New(
					errs.CodeValidation,
					fmt.Sprintf("Mod %q cannot depend on itself", m.ID),
					map[string]any{"modId": m.ID},
				)
			}
			depIdx, ok := modIndex[depID]
			if !ok {
				return errs.New(
					errs.CodeValidation,
					fmt.Sprintf("Mod %q requires unknown mod %q", m.ID, depID),
					map[string]any{"modId": m.ID, "dependencyId": depID},
				)
			}
			if c.Mods[depIdx].GameID != m.GameID {
				return errs.New(
					errs.CodeValidation,
					fmt.Sprintf("Mod %q (%s) cannot depend on cross-game mod %q (%s)", m.ID, m.GameID, depID, c.Mods[depIdx].GameID),
					map[string]any{"modId": m.ID, "dependencyId": depID},
				)
			}
		}
	}

	// 3-color DFS: 0 = unvisited, 1 = visiting, 2 = visited.
	color := make([]uint8, len(c.Mods))
	var visit func(idx int) error
	visit = func(idx int) error {
		color[idx] = 1
		for _, depID := range c.Mods[idx].Requires {
			depIdx := modIndex[depID]
			switch color[depIdx] {
			case 1:
				return errs.New(
					errs.CodeValidation,
					fmt.Sprintf("Cyclic dependency detected involving %q", depID),
					map[string]any{"modId": c.Mods[idx].ID, "dependencyId": depID},
				)
			case 0:
				if err := visit(depIdx); err != nil {
					return err
				}
			}
		}
		color[idx] = 2
		return nil
	}

	for i := range c.Mods {
		if color[i] == 0 {
			if err := visit(i); err != nil {
				return err
			}
		}
	}
	return nil
}

func validateHTTPSURL(rawURL, label string) (string, error) {
	trimmed := strings.TrimSpace(rawURL)
	u, err := url.Parse(trimmed)
	if err != nil || !strings.EqualFold(u.Scheme, "https") || u.Host == "" {
		return "", errs.New(
			errs.CodeValidation,
			fmt.Sprintf("%s must be a valid https:// URL", label),
			map[string]any{"url": rawURL},
		)
	}
	return trimmed, nil
}

func isValidSHA256Hex(s string) bool {
	if len(s) != 64 {
		return false
	}
	_, err := hex.DecodeString(s)
	return err == nil
}
