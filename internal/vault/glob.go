package vault

import (
	"fmt"
	"strings"

	"github.com/renreirin/Rainstaller/internal/errs"
)

// NormalizeRelPath converts backslashes to forward slashes and rejects empty,
// absolute, drive-letter, dot, empty-segment, NUL-containing, or traversal paths.
func NormalizeRelPath(p string) (string, error) {
	if strings.TrimSpace(p) == "" {
		return "", errs.New(errs.CodeValidation, "Path must not be empty")
	}
	if strings.ContainsRune(p, '\x00') {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains NUL byte", p))
	}

	norm := strings.ReplaceAll(p, `\`, "/")
	if strings.HasPrefix(norm, "/") {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Absolute path %q is not allowed", p))
	}
	if len(norm) >= 2 && isASCIIAlpha(norm[0]) && norm[1] == ':' {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Drive-letter path %q is not allowed", p))
	}
	if strings.ContainsRune(norm, ':') {
		return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains forbidden ':' character", p))
	}

	for _, seg := range strings.Split(norm, "/") {
		if seg == "" {
			return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains an empty segment", p))
		}
		if seg == "." || seg == ".." {
			return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains forbidden segment %q", p, seg))
		}
		if strings.HasSuffix(seg, ".") || strings.HasSuffix(seg, " ") {
			return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains segment %q with trailing dot or space", p, seg))
		}
		if isWindowsReservedName(seg) {
			return "", errs.New(errs.CodeValidation, fmt.Sprintf("Path %q contains reserved Windows device name %q", p, seg))
		}
	}
	return norm, nil
}

// MatchGlob performs case-insensitive glob matching over slash-normalized paths,
// supporting '*' within a single path segment and '**' across zero or more segments.
func MatchGlob(pattern, relPath string) bool {
	pat := strings.ToLower(strings.ReplaceAll(pattern, `\`, "/"))
	rel := strings.ToLower(strings.ReplaceAll(relPath, `\`, "/"))
	if pat == "" || rel == "" {
		return false
	}

	patSegs := strings.Split(pat, "/")
	pathSegs := strings.Split(rel, "/")
	m, n := len(patSegs), len(pathSegs)

	dp := make([][]bool, m+1)
	for i := range dp {
		dp[i] = make([]bool, n+1)
	}
	dp[0][0] = true
	for i := 1; i <= m; i++ {
		if patSegs[i-1] == "**" {
			dp[i][0] = dp[i-1][0]
		}
	}

	for i := 1; i <= m; i++ {
		pSeg := patSegs[i-1]
		for j := 1; j <= n; j++ {
			if pSeg == "**" {
				dp[i][j] = dp[i-1][j] || dp[i][j-1]
			} else if dp[i-1][j-1] && matchSegment(pSeg, pathSegs[j-1]) {
				dp[i][j] = true
			}
		}
	}
	return dp[m][n]
}

// matchSegment matches a single path segment supporting '*' wildcards in O(|p|+|s|) time.
func matchSegment(pat, s string) bool {
	pi, si := 0, 0
	starIdx, matchIdx := -1, 0
	for si < len(s) {
		if pi < len(pat) && pat[pi] == s[si] {
			pi++
			si++
		} else if pi < len(pat) && pat[pi] == '*' {
			starIdx = pi
			matchIdx = si
			pi++
		} else if starIdx != -1 {
			pi = starIdx + 1
			matchIdx++
			si = matchIdx
		} else {
			return false
		}
	}
	for pi < len(pat) && pat[pi] == '*' {
		pi++
	}
	return pi == len(pat)
}

func isASCIIAlpha(b byte) bool {
	return (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z')
}

func isWindowsReservedName(name string) bool {
	stem := name
	if i := strings.IndexByte(stem, '.'); i >= 0 {
		stem = stem[:i]
	}
	switch strings.ToUpper(stem) {
	case "CON", "PRN", "AUX", "NUL",
		"COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
		"LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9":
		return true
	}
	return false
}
