package download

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/renreirin/Rainstaller/internal/config"
	"github.com/renreirin/Rainstaller/internal/errs"
)

func TestDownloadStreamsProgressAndVerifiesSHA256(t *testing.T) {
	payload := bytes.Repeat([]byte("rainstaller-test-payload-0123456789\n"), 2048)
	sumBytes := sha256.Sum256(payload)
	wantSHA := hex.EncodeToString(sumBytes[:])

	var gotUA string
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotUA = r.Header.Get("User-Agent")
		w.Header().Set("Content-Type", "application/octet-stream")
		_, _ = w.Write(payload)
	}))
	defer srv.Close()

	dl := New(srv.Client(), config.UserAgent)
	dest := filepath.Join(t.TempDir(), "mod.zip")

	var mu sync.Mutex
	var events []Progress
	size, gotSHA, err := dl.Download(context.Background(), "mod-a", srv.URL+"/mod.zip", dest, wantSHA, func(p Progress) {
		mu.Lock()
		events = append(events, p)
		mu.Unlock()
	})
	if err != nil {
		t.Fatalf("Download() error = %v", err)
	}
	if gotUA != config.UserAgent {
		t.Fatalf("User-Agent = %q, want %q", gotUA, config.UserAgent)
	}
	if size != int64(len(payload)) {
		t.Fatalf("size = %d, want %d", size, len(payload))
	}
	if gotSHA != wantSHA {
		t.Fatalf("sha256 = %q, want %q", gotSHA, wantSHA)
	}
	if len(events) == 0 {
		t.Fatal("expected at least one progress event")
	}
	last := events[len(events)-1]
	if last.ModID != "mod-a" || last.Percent != 100 || last.BytesDownloaded != int64(len(payload)) || last.TotalBytes != int64(len(payload)) {
		t.Fatalf("unexpected final progress: %+v", last)
	}
	gotData, err := os.ReadFile(dest)
	if err != nil {
		t.Fatalf("read dest: %v", err)
	}
	if !bytes.Equal(gotData, payload) {
		t.Fatal("downloaded file content mismatch")
	}
	if _, err := os.Stat(dest + ".part"); !os.IsNotExist(err) {
		t.Fatalf("expected .part file removed, stat err = %v", err)
	}
	if dl.HasActive() {
		t.Fatal("expected HasActive() == false after completion")
	}
}

func TestDownloadSHA256MismatchDeletesPartAndReturnsCode(t *testing.T) {
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("hello world"))
	}))
	defer srv.Close()

	dl := New(srv.Client(), config.UserAgent)
	dest := filepath.Join(t.TempDir(), "mod.zip")
	badSHA := "0000000000000000000000000000000000000000000000000000000000000000"

	_, _, err := dl.Download(context.Background(), "mod-bad", srv.URL+"/mod.zip", dest, badSHA, nil)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeSHA256Mismatch {
		t.Fatalf("err = %v, want *errs.AppError with code %s", err, errs.CodeSHA256Mismatch)
	}
	if _, err := os.Stat(dest); !os.IsNotExist(err) {
		t.Fatalf("expected dest absent on mismatch, err = %v", err)
	}
	if _, err := os.Stat(dest + ".part"); !os.IsNotExist(err) {
		t.Fatalf("expected .part absent on mismatch, err = %v", err)
	}
}

func TestDownloadCancelCleansUpPartFile(t *testing.T) {
	started := make(chan struct{})
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Length", "1048576")
		_, _ = w.Write(bytes.Repeat([]byte("a"), 4096))
		if f, ok := w.(http.Flusher); ok {
			f.Flush()
		}
		select {
		case <-started:
		default:
			close(started)
		}
		<-r.Context().Done()
	}))
	defer srv.Close()

	dl := New(srv.Client(), config.UserAgent)
	dest := filepath.Join(t.TempDir(), "slow.zip")

	errCh := make(chan error, 1)
	go func() {
		_, _, err := dl.Download(context.Background(), "mod-slow", srv.URL+"/slow.zip", dest, "", nil)
		errCh <- err
	}()

	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("timed out waiting for slow server to start streaming")
	}

	if !dl.HasActive() {
		t.Fatal("expected HasActive() == true during active download")
	}
	if !dl.Cancel("mod-slow") {
		t.Fatal("expected Cancel(mod-slow) to return true")
	}

	var err error
	select {
	case err = <-errCh:
	case <-time.After(5 * time.Second):
		t.Fatal("timed out waiting for cancelled download to return")
	}

	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeCancelled {
		t.Fatalf("err = %v, want *errs.AppError with code %s", err, errs.CodeCancelled)
	}
	if _, err := os.Stat(dest); !os.IsNotExist(err) {
		t.Fatalf("expected dest absent on cancel, err = %v", err)
	}
	if _, err := os.Stat(dest + ".part"); !os.IsNotExist(err) {
		t.Fatalf("expected .part absent on cancel, err = %v", err)
	}
	if dl.HasActive() {
		t.Fatal("expected HasActive() == false after cancellation")
	}
	if dl.Cancel("mod-slow") {
		t.Fatal("expected second Cancel(mod-slow) to return false")
	}
}

func TestDownloadRejectsHTTPAndHTTPSDowngradeRedirect(t *testing.T) {
	httpSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("insecure"))
	}))
	defer httpSrv.Close()

	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, httpSrv.URL+"/downgraded.zip", http.StatusFound)
	}))
	defer tlsSrv.Close()

	dl := New(tlsSrv.Client(), config.UserAgent)
	dest := filepath.Join(t.TempDir(), "mod.zip")

	_, _, err := dl.Download(context.Background(), "mod-http", httpSrv.URL+"/mod.zip", dest, "", nil)
	appErr, ok := errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("http URL err = %v, want *errs.AppError with code %s", err, errs.CodeValidation)
	}

	_, _, err = dl.Download(context.Background(), "mod-redir", tlsSrv.URL+"/redirect", dest, "", nil)
	appErr, ok = errs.As(err)
	if !ok || appErr.Code != errs.CodeValidation {
		t.Fatalf("downgrade redirect err = %v, want *errs.AppError with code %s", err, errs.CodeValidation)
	}
	if _, err := os.Stat(dest + ".part"); !os.IsNotExist(err) {
		t.Fatalf("expected no .part file, err = %v", err)
	}
}
