export type AppErrorCode =
  | 'ERR_CONFLICT'
  | 'ERR_DEPENDENTS'
  | 'ERR_MISSING_DEPS'
  | 'ERR_ENABLED_MODS_EXIST'
  | 'ERR_GAME_EXE_MISSING'
  | 'ERR_SHA256_MISMATCH'
  | 'ERR_CANCELLED'
  | 'ERR_SCHEMA_UNSUPPORTED'
  | 'ERR_VALIDATION'
  | 'ERR_BUSY'
  | 'ERR_NOT_FOUND'
  | 'ERR_UNKNOWN';

export interface AppError {
  code: AppErrorCode;
  message: string;
  details?: Record<string, unknown>;
}

export type CatalogSource = 'remote' | 'cache' | 'none';

export interface GameDetect {
  steamAppId?: number;
  steamFolderName?: string;
  executable: string;
}

export interface Game {
  id: string;
  name: string;
  detect: GameDetect;
}

export interface ModDownload {
  url: string;
  filename: string;
  size?: number;
  sha256?: string;
}

export interface ModInstall {
  type: string;
  targetDir: string;
  targetName?: string;
  stripPrefix?: string;
  exclude?: string[];
  preservePaths?: string[];
}

export interface Mod {
  id: string;
  gameId: string;
  name: string;
  summary: string;
  description?: string;
  author?: string;
  version: string;
  role?: string;
  tags?: string[];
  requires?: string[];
  download: ModDownload;
  install: ModInstall;
  unsupportedStrategy: boolean;
}

export interface Catalog {
  schemaVersion: number;
  catalogId: string;
  catalogName: string;
  updatedAt: string;
  games: Game[];
  mods: Mod[];
}

export interface FetchResult {
  catalog: Catalog | null;
  source: CatalogSource;
  etag?: string;
  fetchedAt?: string;
  offlineError?: string;
}

export interface CatalogMeta {
  source: CatalogSource;
  url?: string;
  etag?: string;
  fetchedAt?: string;
  updatedAt?: string;
  gameCount: number;
  modCount: number;
}

export interface DetectResult {
  path: string;
  verified: boolean;
  source: 'appmanifest' | 'folder-fallback' | 'none';
}

export interface DeployedFile {
  relPath: string;
  sha256: string;
  size: number;
  backedUp: boolean;
  preserve: boolean;
  preservedOnDisable?: boolean;
}

export interface BackupEntry {
  relPath: string;
  backupFile: string;
  sha256: string;
  size: number;
}

export type InstalledModStatus = 'ok' | 'drifted' | 'missing-vault';

export interface InstalledMod {
  id: string;
  gameId: string;
  name?: string;
  version: string;
  role?: string;
  enabled: boolean;
  status?: InstalledModStatus;
  requires?: string[];
  installedAt?: string;
  updatedAt?: string;
  files: DeployedFile[];
}

export interface GameState {
  deployedRoot?: string;
  mods: Record<string, InstalledMod>;
  backups?: Record<string, BackupEntry>;
}

export type ThemeMode = 'light' | 'dark' | 'system';

export interface AppSettings {
  schemaVersion: number;
  theme: ThemeMode;
  catalogUrl: string;
  vaultRoot: string;
  gameFolders: Record<string, string>;
}

/** UpdateSettings only accepts theme and catalogUrl; folder/vault changes have dedicated methods. */
export interface AppSettingsPatch {
  theme?: ThemeMode;
  catalogUrl?: string;
}

export interface StorageStats {
  vaultBytes: number;
  backupBytes: number;
  orphanBytes: number;
  vaultRoot: string;
}

export interface StorageMigrateProgress {
  stage: string;
  filesCopied: number;
  totalFiles: number;
  bytesCopied: number;
  totalBytes: number;
  percent: number;
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseUrl: string;
  notes: string;
  exeUrl: string;
  sha256Url: string;
  publishedAt: string;
}

export interface DownloadProgress {
  modId: string;
  bytesDownloaded: number;
  totalBytes: number;
  percent: number;
  speedBytesPerSec: number;
  etaSeconds: number;
}

export interface ModOpEvent {
  gameId: string;
  modId: string;
  stage: string;
  percent: number;
  message: string;
}

export interface InstallResult {
  installed: string[];
  notices?: string[];
}

export interface UpdateAllResult {
  updated: string[];
  failed?: Record<string, AppError>;
}

export interface VerifyResult {
  ok: boolean;
  missing?: string[];
  corrupted?: string[];
  vaultMissing: boolean;
  modifiedConfigs?: string[];
}

export interface StateChangedEvent {
  gameId: string;
}

export interface MergedModItem {
  id: string;
  gameId: string;
  name: string;
  summary: string;
  description?: string;
  author?: string;
  role?: string;
  tags: string[];
  requires: string[];
  version: string;
  installedVersion?: string;
  catalogMod?: Mod;
  installed?: InstalledMod;
  unlisted: boolean;
  enabled: boolean;
  hasUpdate: boolean;
  status: 'not-installed' | InstalledModStatus;
  unsupportedStrategy: boolean;
  busy: boolean;
  progress?: DownloadProgress;
  opStage?: string;
  opMessage?: string;
}

export type PendingDialog =
  | {
      kind: 'dependentDisable';
      gameId: string;
      modId: string;
      modName: string;
      dependents: string[];
      message: string;
    }
  | {
      kind: 'dependentUninstall';
      gameId: string;
      modId: string;
      modName: string;
      dependents: string[];
      removeModifiedConfigs: boolean;
      message: string;
    }
  | {
      kind: 'missingDepsEnable';
      gameId: string;
      modId: string;
      modName: string;
      missingDeps: string[];
      disabledDeps: string[];
      notInstalledDeps: string[];
      message: string;
    }
  | {
      kind: 'conflict';
      gameId: string;
      modId: string;
      conflictModId: string;
      path: string;
      message: string;
    }
  | {
      kind: 'folderSwitch';
      gameId: string;
      targetPath: string | null;
      deployedRoot: string;
      message: string;
    }
  | {
      kind: 'unmanagedNotice';
      gameId: string;
      modId: string;
      notices: string[];
    }
  | {
      kind: 'uninstallConfirm';
      gameId: string;
      modId: string;
      modName: string;
      modifiedConfigs: string[];
      hasModifiedConfigs: boolean;
      removeModifiedConfigs: boolean;
    };

export interface WailsEventMap {
  'catalog:source': CatalogSource;
  'download:progress': DownloadProgress;
  'mod:op': ModOpEvent;
  'state:changed': StateChangedEvent;
  'storage:migrate': StorageMigrateProgress;
  'appupdate:progress': DownloadProgress;
}

export interface WailsAppApi {
  fetchCatalog(force: boolean): Promise<FetchResult>;
  getCatalogMeta(): Promise<CatalogMeta>;
  detectGameFolder(gameId: string): Promise<DetectResult>;
  setGameFolder(gameId: string, path: string): Promise<void>;
  resetGameFolder(gameId: string): Promise<void>;
  chooseFolder(title: string): Promise<string>;
  openFolder(path: string): Promise<void>;
  verifyGameFolder(gameId: string): Promise<boolean>;
  getGameState(gameId: string): Promise<GameState>;
  installMod(gameId: string, modId: string): Promise<InstallResult>;
  cancelOperation(modId: string): Promise<boolean>;
  enableMod(gameId: string, modId: string, cascade: boolean): Promise<string[]>;
  disableMod(gameId: string, modId: string, cascade: boolean): Promise<string[]>;
  updateMod(gameId: string, modId: string): Promise<void>;
  updateAll(gameId: string): Promise<UpdateAllResult>;
  uninstallMod(
    gameId: string,
    modId: string,
    cascade: boolean,
    removeModifiedConfigs: boolean
  ): Promise<string[]>;
  verifyModIntegrity(gameId: string, modId: string): Promise<VerifyResult>;
  repairMod(gameId: string, modId: string): Promise<void>;
  getSettings(): Promise<AppSettings>;
  updateSettings(patch: AppSettingsPatch): Promise<AppSettings>;
  setVaultRoot(path: string): Promise<void>;
  getStorageStats(): Promise<StorageStats>;
  clearOrphanCache(): Promise<number>;
  getAppVersion(): Promise<string>;
  checkForUpdate(): Promise<UpdateInfo>;
  applyAppUpdate(exeUrl: string, sha256Url: string): Promise<void>;
}
