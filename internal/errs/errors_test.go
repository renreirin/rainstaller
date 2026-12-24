package errs

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"testing"
)

func TestAppErrorWireFormatAndRoundTrip(t *testing.T) {
	details := map[string]any{
		"modId": "gtfo-better-hud",
		"paths": []string{"BepInEx/plugins/BetterHUD.dll"},
	}
	err := New(CodeConflict, "File conflict detected", details)
	raw := err.Error()

	if !strings.HasPrefix(raw, "RAINSTALLER_ERR:") {
		t.Fatalf("expected RAINSTALLER_ERR: prefix, got %q", raw)
	}

	payload := strings.TrimPrefix(raw, "RAINSTALLER_ERR:")
	var decoded AppError
	if uerr := json.Unmarshal([]byte(payload), &decoded); uerr != nil {
		t.Fatalf("failed to unmarshal wire payload %q: %v", payload, uerr)
	}

	if decoded.Code != CodeConflict {
		t.Fatalf("expected code %q, got %q", CodeConflict, decoded.Code)
	}
	if decoded.Message != "File conflict detected" {
		t.Fatalf("expected message %q, got %q", "File conflict detected", decoded.Message)
	}
	if decoded.Details["modId"] != "gtfo-better-hud" {
		t.Fatalf("expected details.modId %q, got %#v", "gtfo-better-hud", decoded.Details["modId"])
	}
}

func TestAppErrorOmitsEmptyDetails(t *testing.T) {
	err := New(CodeNotFound, "Mod not found")
	payload := strings.TrimPrefix(err.Error(), "RAINSTALLER_ERR:")
	if strings.Contains(payload, `"details"`) {
		t.Fatalf("expected empty details to be omitted, got %s", payload)
	}
}

func TestAsUnwrapsWrappedAppError(t *testing.T) {
	orig := New(CodeBusy, "Operation in progress")
	wrapped := fmt.Errorf("set vault root: %w", orig)

	got, ok := As(wrapped)
	if !ok {
		t.Fatalf("expected As to match wrapped AppError")
	}
	if got != orig {
		t.Fatalf("expected %v, got %v", orig, got)
	}

	if _, ok := As(errors.New("plain error")); ok {
		t.Fatalf("expected As to return false for plain error")
	}
	if _, ok := As(nil); ok {
		t.Fatalf("expected As to return false for nil")
	}
}

func TestAllErrorCodesDefined(t *testing.T) {
	codes := []string{
		CodeConflict,
		CodeDependents,
		CodeMissingDeps,
		CodeEnabledModsExist,
		CodeGameExeMissing,
		CodeSHA256Mismatch,
		CodeCancelled,
		CodeSchemaUnsupported,
		CodeValidation,
		CodeBusy,
		CodeNotFound,
	}
	seen := map[string]bool{}
	for _, c := range codes {
		if c == "" {
			t.Fatal("error code must not be empty")
		}
		if seen[c] {
			t.Fatalf("duplicate error code %q", c)
		}
		seen[c] = true
	}
}
