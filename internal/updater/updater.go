package updater

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/download"
	"github.com/renreirin/Rainstaller/internal/errs"
	"github.com/renreirin/Rainstaller/internal/platform"
)

const (
	// ReleaseAPIURL is the default GitHub Releases endpoint for Rainstaller updates.
	ReleaseAPIURL = "https://api.github.com/repos/renreirin/Rainstaller/releases/latest"

	exeAssetName    = "Rainstaller.exe"
	sha256AssetName = "Rainstaller.exe.sha256"
	defaultTimeout  = 30 * time.Second
	maxReleaseBytes = 4 << 20 // 4 MiB
	maxSHA256Bytes  = 4096
)

// UpdateInfo describes the result of checking GitHub Releases for a newer Rainstaller version.
type UpdateInfo struct {
	CurrentVersion string `json:"currentVersion"`
	LatestVersion  string `json:"latestVersion"`
	HasUpdate      bool   `json:"hasUpdate"`
	ReleaseURL     string `json:"releaseUrl"`
	Notes          string `json:"notes"`
	ExeURL         string `json:"exeUrl"`
	SHA256URL      string `json:"sha256Url"`
	PublishedAt    string `json:"publishedAt"`
}

// Updater checks GitHub Releases for updates and applies SHA-256 verified Windows self-updates.
type Updater struct {
	httpClient     *http.Client
	apiURL         string
	currentVersion string
	userAgent      string
	launchFn       func(string) error
}

type githubRelease struct {
	TagName     string        `json:"tag_name"`
	HTMLURL     string        `json:"html_url"`
	Body        string        `json:"body"`
	Draft       bool          `json:"draft"`
	Prerelease  bool          `json:"prerelease"`
	PublishedAt string        `json:"published_at"`
	Assets      []githubAsset `json:"assets"`
}

type githubAsset struct {
	Name               string `json:"name"`
	BrowserDownloadURL string `json:"browser_download_url"`
}

// New constructs an Updater enforcing https:// on requests and redirects.
func New(
	httpClient *http.Client,
	apiURL string,
	currentVersion string,
	userAgent string,
	launchFn func(string) error,
) *Updater {
	var hc http.Client
	if httpClient != nil {
		hc = *httpClient
	}
	prevRedirect := hc.CheckRedirect
	hc.CheckRedirect = func(req *http.Request, via []*http.Request) error {
		if req.URL == nil || !strings.EqualFold(req.URL.Scheme, "https") || req.URL.Host == "" {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Updater redirect must use https:// (got %q)", req.URL),
			)
		}
		if prevRedirect != nil {
			return prevRedirect(req, via)
		}
		if len(via) >= 10 {
			return errors.New("stopped after 10 redirects")
		}
		return nil
	}

	if strings.TrimSpace(apiURL) == "" {
		apiURL = ReleaseAPIURL
	}
	if strings.TrimSpace(currentVersion) == "" {
		currentVersion = config.AppVersion
	}
	if strings.TrimSpace(userAgent) == "" {
		userAgent = config.UserAgent
	}
	if launchFn == nil {
		launchFn = platform.LaunchSwapScript
	}

	return &Updater{
		httpClient:     &hc,
		apiURL:         apiURL,
		currentVersion: currentVersion,
		userAgent:      userAgent,
		launchFn:       launchFn,
	}
}

// Check queries the configured GitHub Releases API endpoint for a newer stable release.
func (u *Updater) Check(ctx context.Context) (UpdateInfo, error) {
	cleanAPIURL, err := validateHTTPSURL(u.apiURL, "Release API URL")
	if err != nil {
		return UpdateInfo{}, err
	}

	reqCtx, cancel := context.WithTimeout(ctx, defaultTimeout)
	defer cancel()

	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, cleanAPIURL, nil)
	if err != nil {
		return UpdateInfo{}, errs.New(errs.CodeValidation, fmt.Sprintf("Build release check request: %v", err))
	}
	req.Header.Set("User-Agent", u.userAgent)
	req.Header.Set("Accept", "application/vnd.github+json")

	resp, err := u.httpClient.Do(req)
	if err != nil {
		if appErr, ok := errs.As(err); ok {
			return UpdateInfo{}, appErr
		}
		return UpdateInfo{}, fmt.Errorf("updater: check release: %w", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return UpdateInfo{}, fmt.Errorf("updater: release API returned HTTP %d", resp.StatusCode)
	}

	body, err := io.ReadAll(io.LimitReader(resp.Body, maxReleaseBytes+1))
	if err != nil {
		return UpdateInfo{}, fmt.Errorf("updater: read release response: %w", err)
	}
	if len(body) > maxReleaseBytes {
		return UpdateInfo{}, errs.New(errs.CodeValidation, "Release API response exceeds size limit")
	}

	var rel githubRelease
	if err := json.Unmarshal(body, &rel); err != nil {
		return UpdateInfo{}, errs.New(errs.CodeValidation, fmt.Sprintf("Parse release JSON: %v", err))
	}

	info := UpdateInfo{CurrentVersion: u.currentVersion}
	if rel.Draft || rel.Prerelease {
		return info, nil
	}

	var releaseURL string
	if rawHTML := strings.TrimSpace(rel.HTMLURL); rawHTML != "" {
		releaseURL, err = validateHTTPSURL(rawHTML, "Release page URL")
		if err != nil {
			return UpdateInfo{}, err
		}
	}

	var exeURL, sha256URL string
	for _, asset := range rel.Assets {
		switch asset.Name {
		case exeAssetName:
			exeURL, err = validateHTTPSURL(asset.BrowserDownloadURL, "Release executable URL")
			if err != nil {
				return UpdateInfo{}, err
			}
		case sha256AssetName:
			sha256URL, err = validateHTTPSURL(asset.BrowserDownloadURL, "Release SHA-256 URL")
			if err != nil {
				return UpdateInfo{}, err
			}
		}
	}

	info.LatestVersion = strings.TrimSpace(rel.TagName)
	info.ReleaseURL = releaseURL
	info.Notes = rel.Body
	info.ExeURL = exeURL
	info.SHA256URL = sha256URL
	info.PublishedAt = strings.TrimSpace(rel.PublishedAt)
	info.HasUpdate = exeURL != "" && sha256URL != "" && CompareVersions(u.currentVersion, info.LatestVersion) < 0
	return info, nil
}

// Apply downloads sha256URL, streams exeURL with strict SHA-256 verification, writes a
// Windows swap script, and launches it detached via launchFn.
func (u *Updater) Apply(
	ctx context.Context,
	exeURL, sha256URL, currentExePath string,
	onProgress func(download.Progress),
) (string, error) {
	cleanExeURL, err := validateHTTPSURL(exeURL, "Executable download URL")
	if err != nil {
		return "", err
	}
	cleanSHAURL, err := validateHTTPSURL(sha256URL, "SHA-256 download URL")
	if err != nil {
		return "", err
	}
	cleanTargetExe, err := validateTargetExePath(currentExePath)
	if err != nil {
		return "", err
	}

	wantSHA, err := u.fetchSHA256(ctx, cleanSHAURL)
	if err != nil {
		return "", err
	}

	stageDir, err := os.MkdirTemp("", "rainstaller-update-*")
	if err != nil {
		return "", fmt.Errorf("updater: create staging dir: %w", err)
	}
	cleanupStage := true
	defer func() {
		if cleanupStage {
			_ = os.RemoveAll(stageDir)
		}
	}()

	stagedExe := filepath.Join(stageDir, exeAssetName)
	dl := download.New(u.httpClient, u.userAgent)
	if _, _, err := dl.Download(ctx, "app-update", cleanExeURL, stagedExe, wantSHA, onProgress); err != nil {
		return "", err
	}

	script := GenerateSwapScript(os.Getpid(), cleanTargetExe, stagedExe)
	scriptPath := filepath.Join(stageDir, "rainstaller-swap.cmd")
	if err := os.WriteFile(scriptPath, []byte(script), 0o700); err != nil {
		return "", fmt.Errorf("updater: write swap script: %w", err)
	}

	if err := u.launchFn(scriptPath); err != nil {
		return "", fmt.Errorf("updater: launch swap script: %w", err)
	}

	cleanupStage = false
	return scriptPath, nil
}

func (u *Updater) fetchSHA256(ctx context.Context, rawURL string) (string, error) {
	reqCtx, cancel := context.WithTimeout(ctx, defaultTimeout)
	defer cancel()

	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, rawURL, nil)
	if err != nil {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Build SHA-256 request: %v", err))
	}
	req.Header.Set("User-Agent", u.userAgent)

	resp, err := u.httpClient.Do(req)
	if err != nil {
		if appErr, ok := errs.As(err); ok {
			return "", appErr
		}
		return "", fmt.Errorf("updater: download SHA-256: %w", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("updater: SHA-256 URL returned HTTP %d", resp.StatusCode)
	}

	body, err := io.ReadAll(io.LimitReader(resp.Body, maxSHA256Bytes+1))
	if err != nil {
		return "", fmt.Errorf("updater: read SHA-256: %w", err)
	}
	if len(body) > maxSHA256Bytes {
		return "", errs.New(errs.CodeValidation, "Release SHA-256 file exceeds size limit")
	}

	return parseSHA256File(string(body))
}

// GenerateSwapScript produces a Windows .cmd script that waits for pid to exit,
// atomically moves stagedExe onto targetExe with retries, relaunches targetExe,
// and deletes itself.
func GenerateSwapScript(pid int, targetExe, stagedExe string) string {
	safeTarget := sanitizeBatchPath(targetExe)
	safeStaged := sanitizeBatchPath(stagedExe)

	lines := []string{
		"@echo off",
		"chcp 65001 >nul",
		"setlocal",
		"set /a WAIT_TRIES=0",
		":wait_loop",
		fmt.Sprintf(`tasklist /FI "PID eq %d" /NH 2>nul | findstr /R "\<%d\>" >nul`, pid, pid),
		"if not errorlevel 1 (",
		"    set /a WAIT_TRIES+=1",
		"    if %WAIT_TRIES% GEQ 60 goto do_swap",
		"    ping -n 2 127.0.0.1 >nul",
		"    goto wait_loop",
		")",
		":do_swap",
		"set /a MOVE_TRIES=0",
		":move_loop",
		fmt.Sprintf(`move /Y "%s" "%s" >nul 2>&1`, safeStaged, safeTarget),
		"if errorlevel 1 (",
		"    set /a MOVE_TRIES+=1",
		"    if %MOVE_TRIES% LSS 15 (",
		"        ping -n 2 127.0.0.1 >nul",
		"        goto move_loop",
		"    )",
		") else (",
		fmt.Sprintf(`    start "" "%s"`, safeTarget),
		")",
		`(goto) 2>nul & del /f /q "%~f0" >nul 2>&1`,
	}
	return strings.Join(lines, "\r\n") + "\r\n"
}

// CompareVersions compares two version strings (with optional leading "v" and SemVer pre-release).
// Returns -1 if current < latest, 0 if equal, and +1 if current > latest.
func CompareVersions(current, latest string) int {
	curCore, curPre := parseVersion(current)
	latCore, latPre := parseVersion(latest)

	n := len(curCore)
	if len(latCore) > n {
		n = len(latCore)
	}
	for i := 0; i < n; i++ {
		var a, b string
		if i < len(curCore) {
			a = curCore[i]
		} else {
			a = "0"
		}
		if i < len(latCore) {
			b = latCore[i]
		} else {
			b = "0"
		}
		if cmp := compareIdent(a, b); cmp != 0 {
			return cmp
		}
	}

	switch {
	case curPre == "" && latPre == "":
		return 0
	case curPre == "":
		return 1
	case latPre == "":
		return -1
	}

	curParts := strings.Split(curPre, ".")
	latParts := strings.Split(latPre, ".")
	m := len(curParts)
	if len(latParts) > m {
		m = len(latParts)
	}
	for i := 0; i < m; i++ {
		if i >= len(curParts) {
			return -1
		}
		if i >= len(latParts) {
			return 1
		}
		if cmp := compareIdent(curParts[i], latParts[i]); cmp != 0 {
			return cmp
		}
	}
	return 0
}

func parseVersion(raw string) ([]string, string) {
	s := strings.TrimSpace(raw)
	s = strings.TrimPrefix(strings.TrimPrefix(s, "v"), "V")
	if idx := strings.IndexByte(s, '+'); idx >= 0 {
		s = s[:idx]
	}
	var pre string
	if idx := strings.IndexByte(s, '-'); idx >= 0 {
		pre = s[idx+1:]
		s = s[:idx]
	}
	if s == "" {
		return []string{"0"}, pre
	}
	return strings.Split(s, "."), pre
}

func compareIdent(a, b string) int {
	ai, aErr := strconv.Atoi(a)
	bi, bErr := strconv.Atoi(b)
	switch {
	case aErr == nil && bErr == nil:
		if ai < bi {
			return -1
		}
		if ai > bi {
			return 1
		}
		return 0
	case aErr == nil:
		return -1
	case bErr == nil:
		return 1
	default:
		return strings.Compare(a, b)
	}
}

func parseSHA256File(raw string) (string, error) {
	clean := strings.TrimPrefix(raw, "\xef\xbb\xbf")
	var firstLine string
	for _, line := range strings.Split(clean, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		if firstLine == "" {
			firstLine = line
		}
		fields := strings.Fields(line)
		if len(fields) >= 2 && strings.EqualFold(filepath.Base(strings.TrimPrefix(fields[1], "*")), exeAssetName) {
			return validateSHA256Hex(fields[0])
		}
	}
	if firstLine == "" {
		return "", errs.New(errs.CodeValidation, "Release SHA-256 file is empty")
	}
	fields := strings.Fields(firstLine)
	return validateSHA256Hex(fields[0])
}

func validateSHA256Hex(raw string) (string, error) {
	sum := strings.ToLower(strings.TrimSpace(raw))
	if len(sum) != 64 {
		return "", errs.New(errs.CodeValidation, "Invalid SHA-256 checksum in release .sha256 file")
	}
	if _, err := hex.DecodeString(sum); err != nil {
		return "", errs.New(errs.CodeValidation, "Invalid SHA-256 checksum in release .sha256 file")
	}
	return sum, nil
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

func validateTargetExePath(p string) (string, error) {
	trimmed := strings.TrimSpace(p)
	if trimmed == "" || strings.ContainsAny(trimmed, "\r\n\x00\"") || !filepath.IsAbs(trimmed) {
		return "", errs.New(errs.CodeValidation, "Invalid current executable path")
	}
	return filepath.Clean(trimmed), nil
}

func sanitizeBatchPath(p string) string {
	replacer := strings.NewReplacer("\r", "", "\n", "", "\x00", "", `"`, "", "%", "%%")
	return replacer.Replace(p)
}
