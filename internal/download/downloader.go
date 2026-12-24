package download

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
)

const (
	progressInterval = 100 * time.Millisecond
	copyBufSize      = 32 * 1024
)

// Progress reports streaming download progress for a mod artifact.
type Progress struct {
	ModID            string  `json:"modId"`
	BytesDownloaded  int64   `json:"bytesDownloaded"`
	TotalBytes       int64   `json:"totalBytes"`
	Percent          float64 `json:"percent"`
	SpeedBytesPerSec float64 `json:"speedBytesPerSec"`
	ETASeconds       float64 `json:"etaSeconds"`
}

type activeDownload struct {
	cancel context.CancelFunc
}

// Downloader streams HTTPS mod artifacts to disk with SHA-256 verification and cancellation.
type Downloader struct {
	httpClient *http.Client
	userAgent  string

	mu     sync.Mutex
	active map[string]*activeDownload
}

// New constructs a Downloader enforcing https:// on initial URLs and redirects.
func New(httpClient *http.Client, userAgent string) *Downloader {
	var hc http.Client
	if httpClient != nil {
		hc = *httpClient
	}
	prevRedirect := hc.CheckRedirect
	hc.CheckRedirect = func(req *http.Request, via []*http.Request) error {
		if req.URL == nil || !strings.EqualFold(req.URL.Scheme, "https") || req.URL.Host == "" {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Download redirect must use https:// (got %q)", req.URL),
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

	ua := strings.TrimSpace(userAgent)
	if ua == "" {
		ua = config.UserAgent
	}

	return &Downloader{
		httpClient: &hc,
		userAgent:  ua,
		active:     make(map[string]*activeDownload),
	}
}

// Cancel aborts an active download for modID and reports whether one was running.
func (d *Downloader) Cancel(modID string) bool {
	d.mu.Lock()
	entry := d.active[modID]
	d.mu.Unlock()
	if entry == nil {
		return false
	}
	entry.cancel()
	return true
}

// HasActive reports whether any download is currently in flight.
func (d *Downloader) HasActive() bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	return len(d.active) > 0
}

// Download streams rawURL to destPath via a .part temp file, verifies expectedSHA256 if non-empty,
// and emits throttled progress updates plus a final 100% update on success.
func (d *Downloader) Download(
	ctx context.Context,
	modID, rawURL, destPath, expectedSHA256 string,
	onProgress func(Progress),
) (int64, string, error) {
	cleanURL, err := validateHTTPSURL(rawURL)
	if err != nil {
		return 0, "", err
	}
	wantSHA := strings.ToLower(strings.TrimSpace(expectedSHA256))
	if wantSHA != "" && !isValidSHA256Hex(wantSHA) {
		return 0, "", errs.New(
			errs.CodeValidation,
			fmt.Sprintf("Invalid expected SHA-256 for %q (expected 64 hex characters)", modID),
			map[string]any{"modId": modID},
		)
	}

	dlCtx, cancel := context.WithCancel(ctx)
	entry := &activeDownload{cancel: cancel}
	d.mu.Lock()
	d.active[modID] = entry
	d.mu.Unlock()
	defer func() {
		cancel()
		d.mu.Lock()
		if d.active[modID] == entry {
			delete(d.active, modID)
		}
		d.mu.Unlock()
	}()

	req, err := http.NewRequestWithContext(dlCtx, http.MethodGet, cleanURL, nil)
	if err != nil {
		return 0, "", errs.New(errs.CodeValidation, fmt.Sprintf("Build download request: %v", err))
	}
	req.Header.Set("User-Agent", d.userAgent)

	resp, err := d.httpClient.Do(req)
	if err != nil {
		if appErr, ok := errs.As(err); ok {
			return 0, "", appErr
		}
		if errors.Is(dlCtx.Err(), context.Canceled) || errors.Is(err, context.Canceled) {
			return 0, "", cancelledErr(modID)
		}
		return 0, "", fmt.Errorf("download %q: %w", modID, err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return 0, "", fmt.Errorf("download %q: unexpected HTTP %d", modID, resp.StatusCode)
	}

	if err := os.MkdirAll(filepath.Dir(destPath), 0o755); err != nil {
		return 0, "", fmt.Errorf("download %q: create dest dir: %w", modID, err)
	}

	partPath := destPath + ".part"
	partFile, err := os.OpenFile(partPath, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		return 0, "", fmt.Errorf("download %q: create temp file: %w", modID, err)
	}

	cleanupPart := true
	defer func() {
		if partFile != nil {
			_ = partFile.Close()
		}
		if cleanupPart {
			_ = os.Remove(partPath)
		}
	}()

	hasher := sha256.New()
	mw := io.MultiWriter(partFile, hasher)
	buf := make([]byte, copyBufSize)
	totalBytes := resp.ContentLength
	var written int64
	start := time.Now()
	lastEmit := start

	for {
		n, readErr := resp.Body.Read(buf)
		if n > 0 {
			nw, writeErr := mw.Write(buf[:n])
			written += int64(nw)
			if writeErr != nil {
				return 0, "", fmt.Errorf("download %q: write temp file: %w", modID, writeErr)
			}
			if nw != n {
				return 0, "", fmt.Errorf("download %q: short write", modID)
			}
			now := time.Now()
			if onProgress != nil && now.Sub(lastEmit) >= progressInterval {
				onProgress(buildProgress(modID, written, totalBytes, now.Sub(start), false))
				lastEmit = now
			}
		}
		if readErr == io.EOF {
			break
		}
		if readErr != nil {
			if errors.Is(dlCtx.Err(), context.Canceled) || errors.Is(readErr, context.Canceled) {
				return 0, "", cancelledErr(modID)
			}
			return 0, "", fmt.Errorf("download %q: read body: %w", modID, readErr)
		}
	}

	if errors.Is(dlCtx.Err(), context.Canceled) {
		return 0, "", cancelledErr(modID)
	}

	if err := partFile.Sync(); err != nil {
		return 0, "", fmt.Errorf("download %q: sync temp file: %w", modID, err)
	}
	if err := partFile.Close(); err != nil {
		partFile = nil
		return 0, "", fmt.Errorf("download %q: close temp file: %w", modID, err)
	}
	partFile = nil

	actualSHA := hex.EncodeToString(hasher.Sum(nil))
	if wantSHA != "" && actualSHA != wantSHA {
		return 0, "", errs.New(
			errs.CodeSHA256Mismatch,
			fmt.Sprintf("SHA-256 verification failed for %q", modID),
			map[string]any{
				"modId":    modID,
				"expected": wantSHA,
				"actual":   actualSHA,
			},
		)
	}

	if err := os.Rename(partPath, destPath); err != nil {
		return 0, "", fmt.Errorf("download %q: commit file: %w", modID, err)
	}
	cleanupPart = false

	if onProgress != nil {
		onProgress(buildProgress(modID, written, totalBytes, time.Since(start), true))
	}
	return written, actualSHA, nil
}

func buildProgress(modID string, written, total int64, elapsed time.Duration, done bool) Progress {
	var speed float64
	if elapsed > 0 {
		speed = float64(written) / elapsed.Seconds()
	}
	p := Progress{
		ModID:            modID,
		BytesDownloaded:  written,
		TotalBytes:       total,
		SpeedBytesPerSec: speed,
	}
	if done {
		if total <= 0 {
			p.TotalBytes = written
		}
		p.Percent = 100
		p.ETASeconds = 0
		return p
	}
	if total > 0 {
		p.Percent = math.Min(100, float64(written)*100/float64(total))
		if speed > 0 && written < total {
			p.ETASeconds = float64(total-written) / speed
		}
	}
	return p
}

func validateHTTPSURL(rawURL string) (string, error) {
	trimmed := strings.TrimSpace(rawURL)
	u, err := url.Parse(trimmed)
	if err != nil || !strings.EqualFold(u.Scheme, "https") || u.Host == "" {
		return "", errs.New(
			errs.CodeValidation,
			"Download URL must be a valid https:// URL",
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

func cancelledErr(modID string) *errs.AppError {
	return errs.New(
		errs.CodeCancelled,
		fmt.Sprintf("Download cancelled for %q", modID),
		map[string]any{"modId": modID},
	)
}
