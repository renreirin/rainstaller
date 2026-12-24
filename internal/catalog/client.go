package catalog

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
)

const (
	defaultTimeout  = 30 * time.Second
	maxCatalogBytes = 16 << 20 // 16 MiB
)

type cacheEnvelope struct {
	URL       string   `json:"url,omitempty"`
	ETag      string   `json:"etag,omitempty"`
	FetchedAt string   `json:"fetchedAt,omitempty"`
	Catalog   *Catalog `json:"catalog"`
}

// Client fetches, validates, and atomically caches remote HTTPS catalogs using ETag revalidation.
type Client struct {
	httpClient *http.Client
	cachePath  string
	userAgent  string

	mu   sync.Mutex
	meta *CatalogMeta
}

// NewClient constructs a catalog Client enforcing HTTPS on requests and redirects.
func NewClient(httpClient *http.Client, cachePath string, userAgent string) *Client {
	var hc http.Client
	if httpClient != nil {
		hc = *httpClient
	} else {
		hc = http.Client{Timeout: defaultTimeout}
	}
	prevRedirect := hc.CheckRedirect
	hc.CheckRedirect = func(req *http.Request, via []*http.Request) error {
		if req.URL == nil || !strings.EqualFold(req.URL.Scheme, "https") || req.URL.Host == "" {
			return errs.New(
				errs.CodeValidation,
				fmt.Sprintf("Catalog redirect must use https:// (got %q)", req.URL),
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

	return &Client{
		httpClient: &hc,
		cachePath:  cachePath,
		userAgent:  ua,
	}
}

// Fetch retrieves the catalog from rawURL over HTTPS, validating before persisting to cache.
// On network failure it falls back to valid cached data (source: "cache") or returns source: "none".
func (c *Client) Fetch(ctx context.Context, rawURL string, force bool) (FetchResult, error) {
	cleanURL, err := validateHTTPSURL(rawURL, "Catalog URL")
	if err != nil {
		return FetchResult{}, err
	}

	var cached *cacheEnvelope
	if entry, err := c.loadCacheEntry(); err == nil && entry != nil && (entry.URL == "" || entry.URL == cleanURL) {
		cached = entry
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, cleanURL, nil)
	if err != nil {
		return FetchResult{}, errs.New(errs.CodeValidation, fmt.Sprintf("Build catalog request: %v", err))
	}
	req.Header.Set("User-Agent", c.userAgent)
	req.Header.Set("Accept", "application/json")
	if force {
		req.Header.Set("Cache-Control", "no-cache")
	} else if cached != nil && cached.ETag != "" {
		req.Header.Set("If-None-Match", cached.ETag)
	}

	resp, err := c.httpClient.Do(req)
	if err != nil {
		if appErr, isAppErr := errs.As(err); isAppErr {
			return FetchResult{}, appErr
		}
		return c.offlineResult(cached, err.Error()), nil
	}
	defer resp.Body.Close()

	switch resp.StatusCode {
	case http.StatusNotModified:
		if cached == nil {
			return FetchResult{}, errs.New(errs.CodeValidation, "Catalog server returned 304 without a cached catalog")
		}
		etag := resp.Header.Get("ETag")
		if etag == "" {
			etag = cached.ETag
		}
		fetchedAt := time.Now().UTC().Format(time.RFC3339)
		if etag != cached.ETag {
			_ = c.saveCache(cacheEnvelope{
				URL:       cleanURL,
				ETag:      etag,
				FetchedAt: fetchedAt,
				Catalog:   cached.Catalog,
			})
		}
		c.setMeta(metaFrom("remote", cleanURL, etag, fetchedAt, cached.Catalog))
		return FetchResult{
			Catalog:   cached.Catalog,
			Source:    "remote",
			ETag:      etag,
			FetchedAt: fetchedAt,
		}, nil

	case http.StatusOK:
		body, err := io.ReadAll(io.LimitReader(resp.Body, maxCatalogBytes+1))
		if err != nil {
			return c.offlineResult(cached, err.Error()), nil
		}
		if len(body) > maxCatalogBytes {
			return FetchResult{}, errs.New(errs.CodeValidation, "Catalog response exceeds 16 MiB size limit")
		}
		var cat Catalog
		if err := json.Unmarshal(body, &cat); err != nil {
			return FetchResult{}, errs.New(errs.CodeValidation, fmt.Sprintf("Parse catalog JSON: %v", err))
		}
		if err := Validate(&cat); err != nil {
			return FetchResult{}, err
		}

		entry := cacheEnvelope{
			URL:       cleanURL,
			ETag:      resp.Header.Get("ETag"),
			FetchedAt: time.Now().UTC().Format(time.RFC3339),
			Catalog:   &cat,
		}
		if err := c.saveCache(entry); err != nil {
			return FetchResult{}, err
		}
		c.setMeta(metaFrom("remote", cleanURL, entry.ETag, entry.FetchedAt, &cat))
		return FetchResult{
			Catalog:   &cat,
			Source:    "remote",
			ETag:      entry.ETag,
			FetchedAt: entry.FetchedAt,
		}, nil

	default:
		return c.offlineResult(cached, fmt.Sprintf("HTTP %d from catalog server", resp.StatusCode)), nil
	}
}

// Meta returns metadata for the most recent fetch or the validated on-disk cache.
func (c *Client) Meta() (CatalogMeta, error) {
	c.mu.Lock()
	if c.meta != nil {
		m := *c.meta
		c.mu.Unlock()
		return m, nil
	}
	c.mu.Unlock()

	entry, err := c.loadCacheEntry()
	if err != nil {
		return CatalogMeta{}, err
	}
	if entry == nil {
		return CatalogMeta{Source: "none"}, nil
	}
	return metaFrom("cache", entry.URL, entry.ETag, entry.FetchedAt, entry.Catalog), nil
}

// LoadCache returns the validated cached catalog and its ETag, or (nil, "", nil) if absent or corrupt.
func (c *Client) LoadCache() (*Catalog, string, error) {
	entry, err := c.loadCacheEntry()
	if err != nil || entry == nil {
		return nil, "", err
	}
	return entry.Catalog, entry.ETag, nil
}

func (c *Client) loadCacheEntry() (*cacheEnvelope, error) {
	c.mu.Lock()
	raw, err := os.ReadFile(c.cachePath)
	c.mu.Unlock()
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil, nil
		}
		return nil, fmt.Errorf("catalog: read cache %s: %w", c.cachePath, err)
	}

	var entry cacheEnvelope
	if err := json.Unmarshal(raw, &entry); err != nil || entry.Catalog == nil {
		return nil, nil
	}
	if err := Validate(entry.Catalog); err != nil {
		return nil, nil
	}
	return &entry, nil
}

func (c *Client) saveCache(entry cacheEnvelope) error {
	data, err := json.MarshalIndent(entry, "", "  ")
	if err != nil {
		return fmt.Errorf("catalog: encode cache: %w", err)
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	return config.WriteFileAtomic(c.cachePath, append(data, '\n'), 0o644)
}

func (c *Client) offlineResult(cached *cacheEnvelope, reason string) FetchResult {
	if cached != nil {
		c.setMeta(metaFrom("cache", cached.URL, cached.ETag, cached.FetchedAt, cached.Catalog))
		return FetchResult{
			Catalog:      cached.Catalog,
			Source:       "cache",
			ETag:         cached.ETag,
			FetchedAt:    cached.FetchedAt,
			OfflineError: reason,
		}
	}
	c.setMeta(CatalogMeta{Source: "none"})
	return FetchResult{
		Catalog:      nil,
		Source:       "none",
		OfflineError: reason,
	}
}

func (c *Client) setMeta(m CatalogMeta) {
	c.mu.Lock()
	c.meta = &m
	c.mu.Unlock()
}

func metaFrom(source, rawURL, etag, fetchedAt string, cat *Catalog) CatalogMeta {
	m := CatalogMeta{
		Source:    source,
		URL:       rawURL,
		ETag:      etag,
		FetchedAt: fetchedAt,
	}
	if cat != nil {
		m.UpdatedAt = cat.UpdatedAt
		m.GameCount = len(cat.Games)
		m.ModCount = len(cat.Mods)
	}
	return m
}
