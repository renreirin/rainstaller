package catalog

const SupportedSchemaVersion = 1

// Catalog represents a remote or cached Rainstaller mod catalog (schemaVersion 1).
type Catalog struct {
	SchemaVersion int    `json:"schemaVersion"`
	CatalogID     string `json:"catalogId"`
	CatalogName   string `json:"catalogName"`
	UpdatedAt     string `json:"updatedAt"`
	Games         []Game `json:"games"`
	Mods          []Mod  `json:"mods"`
}

// Game describes a supported game entry and how Steam auto-detection locates it.
type Game struct {
	ID     string     `json:"id"`
	Name   string     `json:"name"`
	Detect GameDetect `json:"detect"`
}

// GameDetect defines detection hints for locating a game folder.
type GameDetect struct {
	SteamAppID      int    `json:"steamAppId,omitempty"`
	SteamFolderName string `json:"steamFolderName,omitempty"`
	Executable      string `json:"executable"`
}

// Mod describes a mod entry published in the catalog.
type Mod struct {
	ID                  string      `json:"id"`
	GameID              string      `json:"gameId"`
	Name                string      `json:"name"`
	Summary             string      `json:"summary"`
	Description         string      `json:"description,omitempty"`
	Author              string      `json:"author,omitempty"`
	Version             string      `json:"version"`
	Role                string      `json:"role,omitempty"`
	Tags                []string    `json:"tags,omitempty"`
	Requires            []string    `json:"requires,omitempty"`
	Download            ModDownload `json:"download"`
	Install             ModInstall  `json:"install"`
	UnsupportedStrategy bool        `json:"unsupportedStrategy"`
}

// ModDownload describes the HTTPS artifact for a mod.
type ModDownload struct {
	URL      string `json:"url"`
	Filename string `json:"filename"`
	Size     int64  `json:"size,omitempty"`
	SHA256   string `json:"sha256,omitempty"`
}

// ModInstall describes how a mod artifact is staged into the game folder.
type ModInstall struct {
	Type          string   `json:"type"`
	TargetDir     string   `json:"targetDir"`
	TargetName    string   `json:"targetName,omitempty"`
	StripPrefix   string   `json:"stripPrefix,omitempty"`
	Exclude       []string `json:"exclude,omitempty"`
	PreservePaths []string `json:"preservePaths,omitempty"`
}

// FetchResult is returned by Client.Fetch with catalog source and optional offline error info.
type FetchResult struct {
	Catalog      *Catalog `json:"catalog"`
	Source       string   `json:"source"` // "remote" | "cache" | "none"
	ETag         string   `json:"etag,omitempty"`
	FetchedAt    string   `json:"fetchedAt,omitempty"`
	OfflineError string   `json:"offlineError,omitempty"`
}

// CatalogMeta summarizes the current catalog state without returning all entries.
type CatalogMeta struct {
	Source    string `json:"source"` // "remote" | "cache" | "none"
	URL       string `json:"url,omitempty"`
	ETag      string `json:"etag,omitempty"`
	FetchedAt string `json:"fetchedAt,omitempty"`
	UpdatedAt string `json:"updatedAt,omitempty"`
	GameCount int    `json:"gameCount"`
	ModCount  int    `json:"modCount"`
}
