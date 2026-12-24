package errs

import (
	"encoding/json"
	"errors"
)

const (
	Prefix = "RAINSTALLER_ERR:"

	CodeConflict          = "ERR_CONFLICT"
	CodeDependents        = "ERR_DEPENDENTS"
	CodeMissingDeps       = "ERR_MISSING_DEPS"
	CodeEnabledModsExist  = "ERR_ENABLED_MODS_EXIST"
	CodeGameExeMissing    = "ERR_GAME_EXE_MISSING"
	CodeSHA256Mismatch    = "ERR_SHA256_MISMATCH"
	CodeCancelled         = "ERR_CANCELLED"
	CodeSchemaUnsupported = "ERR_SCHEMA_UNSUPPORTED"
	CodeValidation        = "ERR_VALIDATION"
	CodeBusy              = "ERR_BUSY"
	CodeNotFound          = "ERR_NOT_FOUND"
)

// AppError is a structured, JSON-wire-serialized error shared across the Go backend and Svelte bridge.
type AppError struct {
	Code    string         `json:"code"`
	Message string         `json:"message"`
	Details map[string]any `json:"details,omitempty"`
}

// New constructs an AppError with optional structured details.
func New(code, message string, details ...map[string]any) *AppError {
	var d map[string]any
	if len(details) > 0 && details[0] != nil {
		d = details[0]
	}
	return &AppError{
		Code:    code,
		Message: message,
		Details: d,
	}
}

// Error formats the error as RAINSTALLER_ERR:<json> for Wails IPC parsing.
func (e *AppError) Error() string {
	if e == nil {
		return ""
	}
	b, err := json.Marshal(e)
	if err != nil {
		b, _ = json.Marshal(AppError{Code: e.Code, Message: e.Message})
	}
	return Prefix + string(b)
}

// As unwraps err into an *AppError if one exists in the error chain.
func As(err error) (*AppError, bool) {
	var appErr *AppError
	if errors.As(err, &appErr) {
		return appErr, true
	}
	return nil, false
}
