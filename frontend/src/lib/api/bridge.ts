import type {
  AppError,
  AppErrorCode,
  AppSettings,
  AppSettingsPatch,
  CatalogMeta,
  DetectResult,
  FetchResult,
  GameState,
  InstallResult,
  StorageStats,
  UpdateAllResult,
  UpdateInfo,
  VerifyResult,
  WailsAppApi,
  WailsEventMap
} from '../types/models';

export const ERR_PREFIX = 'RAINSTALLER_ERR:';

interface WailsGoApp {
  FetchCatalog(force: boolean): Promise<FetchResult>;
  GetCatalogMeta(): Promise<CatalogMeta>;
  DetectGameFolder(gameId: string): Promise<DetectResult>;
  SetGameFolder(gameId: string, path: string): Promise<void>;
  ResetGameFolder(gameId: string): Promise<void>;
  ChooseFolder(title: string): Promise<string>;
  OpenFolder(path: string): Promise<void>;
  VerifyGameFolder(gameId: string): Promise<boolean>;
  GetGameState(gameId: string): Promise<GameState>;
  InstallMod(gameId: string, modId: string): Promise<InstallResult>;
  CancelOperation(modId: string): Promise<boolean>;
  EnableMod(gameId: string, modId: string, cascade: boolean): Promise<string[]>;
  DisableMod(gameId: string, modId: string, cascade: boolean): Promise<string[]>;
  UpdateMod(gameId: string, modId: string): Promise<void>;
  UpdateAll(gameId: string): Promise<UpdateAllResult>;
  UninstallMod(
    gameId: string,
    modId: string,
    cascade: boolean,
    removeModifiedConfigs: boolean
  ): Promise<string[]>;
  VerifyModIntegrity(gameId: string, modId: string): Promise<VerifyResult>;
  RepairMod(gameId: string, modId: string): Promise<void>;
  GetSettings(): Promise<AppSettings>;
  UpdateSettings(patch: AppSettingsPatch): Promise<AppSettings>;
  SetVaultRoot(path: string): Promise<void>;
  GetStorageStats(): Promise<StorageStats>;
  ClearOrphanCache(): Promise<number>;
  GetAppVersion(): Promise<string>;
  CheckForUpdate(): Promise<UpdateInfo>;
  ApplyAppUpdate(exeUrl: string, sha256Url: string): Promise<void>;
}

declare global {
  interface Window {
    go?: {
      main?: {
        App?: WailsGoApp;
      };
    };
    runtime?: {
      EventsOn?: (eventName: string, callback: (payload: unknown) => void) => (() => void) | void;
    };
  }
}

export function parseAppError(err: unknown): AppError {
  if (err && typeof err === 'object' && !(err instanceof Error)) {
    const candidate = err as Record<string, unknown>;
    if (typeof candidate.code === 'string' && typeof candidate.message === 'string') {
      const normalized: AppError = {
        code: candidate.code as AppErrorCode,
        message: candidate.message
      };
      if (candidate.details && typeof candidate.details === 'object') {
        normalized.details = candidate.details as Record<string, unknown>;
      }
      return normalized;
    }
  }

  const raw =
    err instanceof Error ? err.message : typeof err === 'string' ? err : String(err ?? '');

  const idx = raw.indexOf(ERR_PREFIX);
  if (idx >= 0) {
    const jsonText = raw.slice(idx + ERR_PREFIX.length);
    try {
      const parsed = JSON.parse(jsonText) as Record<string, unknown>;
      if (parsed && typeof parsed.code === 'string' && typeof parsed.message === 'string') {
        const result: AppError = {
          code: parsed.code as AppErrorCode,
          message: parsed.message
        };
        if (parsed.details && typeof parsed.details === 'object') {
          result.details = parsed.details as Record<string, unknown>;
        }
        return result;
      }
    } catch {
      // Fall through to ERR_UNKNOWN with the raw message.
    }
  }

  return {
    code: 'ERR_UNKNOWN',
    message: raw || 'Unknown error'
  };
}

function getWailsApp(): WailsGoApp {
  const app = typeof window !== 'undefined' ? window.go?.main?.App : undefined;
  if (!app) {
    throw {
      code: 'ERR_UNKNOWN',
      message: 'Wails runtime is not available'
    } satisfies AppError;
  }
  return app;
}

const wailsAdapter: WailsAppApi = {
  fetchCatalog: (force) => getWailsApp().FetchCatalog(force),
  getCatalogMeta: () => getWailsApp().GetCatalogMeta(),
  detectGameFolder: (gameId) => getWailsApp().DetectGameFolder(gameId),
  setGameFolder: (gameId, path) => getWailsApp().SetGameFolder(gameId, path),
  resetGameFolder: (gameId) => getWailsApp().ResetGameFolder(gameId),
  chooseFolder: (title) => getWailsApp().ChooseFolder(title),
  openFolder: (path) => getWailsApp().OpenFolder(path),
  verifyGameFolder: (gameId) => getWailsApp().VerifyGameFolder(gameId),
  getGameState: (gameId) => getWailsApp().GetGameState(gameId),
  installMod: (gameId, modId) => getWailsApp().InstallMod(gameId, modId),
  cancelOperation: (modId) => getWailsApp().CancelOperation(modId),
  enableMod: (gameId, modId, cascade) => getWailsApp().EnableMod(gameId, modId, cascade),
  disableMod: (gameId, modId, cascade) => getWailsApp().DisableMod(gameId, modId, cascade),
  updateMod: (gameId, modId) => getWailsApp().UpdateMod(gameId, modId),
  updateAll: (gameId) => getWailsApp().UpdateAll(gameId),
  uninstallMod: (gameId, modId, cascade, removeModifiedConfigs) =>
    getWailsApp().UninstallMod(gameId, modId, cascade, removeModifiedConfigs),
  verifyModIntegrity: (gameId, modId) => getWailsApp().VerifyModIntegrity(gameId, modId),
  repairMod: (gameId, modId) => getWailsApp().RepairMod(gameId, modId),
  getSettings: () => getWailsApp().GetSettings(),
  updateSettings: (patch) => getWailsApp().UpdateSettings(patch),
  setVaultRoot: (path) => getWailsApp().SetVaultRoot(path),
  getStorageStats: () => getWailsApp().GetStorageStats(),
  clearOrphanCache: () => getWailsApp().ClearOrphanCache(),
  getAppVersion: () => getWailsApp().GetAppVersion(),
  checkForUpdate: () => getWailsApp().CheckForUpdate(),
  applyAppUpdate: (exeUrl, sha256Url) => getWailsApp().ApplyAppUpdate(exeUrl, sha256Url)
};

let activeAdapter: WailsAppApi = wailsAdapter;

export function setApiAdapter(adapter: WailsAppApi | null): void {
  activeAdapter = adapter ?? wailsAdapter;
}

export function resetBridge(): void {
  activeAdapter = wailsAdapter;
}

async function call<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch (err) {
    throw parseAppError(err);
  }
}

export const api: WailsAppApi = {
  fetchCatalog: (force) => call(() => activeAdapter.fetchCatalog(force)),
  getCatalogMeta: () => call(() => activeAdapter.getCatalogMeta()),
  detectGameFolder: (gameId) => call(() => activeAdapter.detectGameFolder(gameId)),
  setGameFolder: (gameId, path) => call(() => activeAdapter.setGameFolder(gameId, path)),
  resetGameFolder: (gameId) => call(() => activeAdapter.resetGameFolder(gameId)),
  chooseFolder: (title) => call(() => activeAdapter.chooseFolder(title)),
  openFolder: (path) => call(() => activeAdapter.openFolder(path)),
  verifyGameFolder: (gameId) => call(() => activeAdapter.verifyGameFolder(gameId)),
  getGameState: (gameId) => call(() => activeAdapter.getGameState(gameId)),
  installMod: (gameId, modId) => call(() => activeAdapter.installMod(gameId, modId)),
  cancelOperation: (modId) => call(() => activeAdapter.cancelOperation(modId)),
  enableMod: (gameId, modId, cascade) =>
    call(() => activeAdapter.enableMod(gameId, modId, cascade)),
  disableMod: (gameId, modId, cascade) =>
    call(() => activeAdapter.disableMod(gameId, modId, cascade)),
  updateMod: (gameId, modId) => call(() => activeAdapter.updateMod(gameId, modId)),
  updateAll: (gameId) => call(() => activeAdapter.updateAll(gameId)),
  uninstallMod: (gameId, modId, cascade, removeModifiedConfigs) =>
    call(() => activeAdapter.uninstallMod(gameId, modId, cascade, removeModifiedConfigs)),
  verifyModIntegrity: (gameId, modId) =>
    call(() => activeAdapter.verifyModIntegrity(gameId, modId)),
  repairMod: (gameId, modId) => call(() => activeAdapter.repairMod(gameId, modId)),
  getSettings: () => call(() => activeAdapter.getSettings()),
  updateSettings: (patch) => call(() => activeAdapter.updateSettings(patch)),
  setVaultRoot: (path) => call(() => activeAdapter.setVaultRoot(path)),
  getStorageStats: () => call(() => activeAdapter.getStorageStats()),
  clearOrphanCache: () => call(() => activeAdapter.clearOrphanCache()),
  getAppVersion: () => call(() => activeAdapter.getAppVersion()),
  checkForUpdate: () => call(() => activeAdapter.checkForUpdate()),
  applyAppUpdate: (exeUrl, sha256Url) =>
    call(() => activeAdapter.applyAppUpdate(exeUrl, sha256Url))
};

export function subscribeEvent<K extends keyof WailsEventMap>(
  name: K,
  cb: (payload: WailsEventMap[K]) => void
): () => void {
  const eventsOn = typeof window !== 'undefined' ? window.runtime?.EventsOn : undefined;
  if (typeof eventsOn !== 'function') {
    return () => {};
  }
  const unsub = eventsOn(name, (payload) => {
    cb(payload as WailsEventMap[K]);
  });
  return typeof unsub === 'function' ? unsub : () => {};
}
