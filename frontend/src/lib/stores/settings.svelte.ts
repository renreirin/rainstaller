import { api, parseAppError, subscribeEvent } from '../api/bridge';
import type {
  AppError,
  AppSettings,
  StorageMigrateProgress,
  StorageStats,
  ThemeMode
} from '../types/models';
import { modsStore } from './mods.svelte';

const THEME_STORAGE_KEY = 'rainstaller.theme';
const DEFAULT_CATALOG_URL =
  'https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json';

function defaultSettings(): AppSettings {
  return {
    schemaVersion: 1,
    theme: 'light',
    catalogUrl: DEFAULT_CATALOG_URL,
    vaultRoot: '',
    gameFolders: {}
  };
}

function writeDocumentTheme(resolved: 'light' | 'dark'): void {
  if (typeof document === 'undefined') return;
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.colorScheme = resolved;
}

export class SettingsStore {
  settings = $state<AppSettings>(defaultSettings());
  storageStats = $state<StorageStats | null>(null);
  migrateProgress = $state<StorageMigrateProgress | null>(null);
  loading = $state(false);
  migrating = $state(false);
  error = $state<AppError | null>(null);

  private unsubMigrate: (() => void) | null = null;
  private mediaQuery: MediaQueryList | null = null;
  private mediaListener: ((event: MediaQueryListEvent) => void) | null = null;

  private detachMediaListener(): void {
    if (this.mediaQuery && this.mediaListener && typeof this.mediaQuery.removeEventListener === 'function') {
      this.mediaQuery.removeEventListener('change', this.mediaListener);
    }
    this.mediaQuery = null;
    this.mediaListener = null;
  }

  applyTheme(theme: ThemeMode): void {
    try {
      localStorage.setItem(THEME_STORAGE_KEY, theme);
    } catch {
      // Ignore storage failures in restricted contexts.
    }

    this.detachMediaListener();

    if (theme === 'system') {
      if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
        const mq = window.matchMedia('(prefers-color-scheme: dark)');
        writeDocumentTheme(mq.matches ? 'dark' : 'light');
        if (typeof mq.addEventListener === 'function') {
          const listener = (event: MediaQueryListEvent) => {
            writeDocumentTheme(event.matches ? 'dark' : 'light');
          };
          mq.addEventListener('change', listener);
          this.mediaQuery = mq;
          this.mediaListener = listener;
        }
      } else {
        writeDocumentTheme('light');
      }
      return;
    }

    writeDocumentTheme(theme);
  }

  init(): () => void {
    this.dispose();
    this.unsubMigrate = subscribeEvent('storage:migrate', (progress) => {
      this.migrateProgress = progress;
    });
    modsStore.setFolderSwitchedHandler(() => this.load());
    return () => this.dispose();
  }

  async load(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      const cfg = await api.getSettings();
      if (cfg) {
        this.settings = cfg;
        this.applyTheme(cfg.theme || 'light');
      }
    } catch (err) {
      this.error = parseAppError(err);
    } finally {
      this.loading = false;
    }
  }

  async setTheme(theme: ThemeMode): Promise<boolean> {
    this.error = null;
    try {
      const updated = await api.updateSettings({ theme });
      this.settings = updated;
      this.applyTheme(updated.theme);
      return true;
    } catch (err) {
      this.error = parseAppError(err);
      return false;
    }
  }

  async setCatalogUrl(catalogUrl: string): Promise<boolean> {
    this.error = null;
    try {
      this.settings = await api.updateSettings({ catalogUrl });
      return true;
    } catch (err) {
      this.error = parseAppError(err);
      return false;
    }
  }

  async setGameFolder(gameId: string, path: string): Promise<boolean> {
    this.error = null;
    try {
      await api.setGameFolder(gameId, path);
      await this.load();
      return true;
    } catch (err) {
      const appErr = parseAppError(err);
      if (appErr.code === 'ERR_ENABLED_MODS_EXIST') {
        const details = appErr.details ?? {};
        modsStore.setPendingDialog({
          kind: 'folderSwitch',
          gameId,
          targetPath: path,
          deployedRoot: typeof details.deployedRoot === 'string' ? details.deployedRoot : '',
          message: appErr.message
        });
        return false;
      }
      this.error = appErr;
      return false;
    }
  }

  async resetGameFolder(gameId: string): Promise<boolean> {
    this.error = null;
    try {
      await api.resetGameFolder(gameId);
      await this.load();
      return true;
    } catch (err) {
      const appErr = parseAppError(err);
      if (appErr.code === 'ERR_ENABLED_MODS_EXIST') {
        const details = appErr.details ?? {};
        modsStore.setPendingDialog({
          kind: 'folderSwitch',
          gameId,
          targetPath: null,
          deployedRoot: typeof details.deployedRoot === 'string' ? details.deployedRoot : '',
          message: appErr.message
        });
        return false;
      }
      this.error = appErr;
      return false;
    }
  }

  async setVaultRoot(path: string): Promise<boolean> {
    this.migrating = true;
    this.migrateProgress = null;
    this.error = null;
    try {
      await api.setVaultRoot(path);
      await this.load();
      await this.loadStorageStats();
      return true;
    } catch (err) {
      this.error = parseAppError(err);
      return false;
    } finally {
      this.migrating = false;
    }
  }

  async loadStorageStats(): Promise<StorageStats | null> {
    try {
      const stats = await api.getStorageStats();
      this.storageStats = stats;
      return stats;
    } catch (err) {
      this.error = parseAppError(err);
      return null;
    }
  }

  async clearOrphanCache(): Promise<number | null> {
    this.error = null;
    try {
      const reclaimed = await api.clearOrphanCache();
      await this.loadStorageStats();
      return reclaimed;
    } catch (err) {
      this.error = parseAppError(err);
      return null;
    }
  }

  dispose(): void {
    this.unsubMigrate?.();
    this.unsubMigrate = null;
    this.detachMediaListener();
    modsStore.setFolderSwitchedHandler(null);
  }

  reset(): void {
    this.dispose();
    this.settings = defaultSettings();
    this.storageStats = null;
    this.migrateProgress = null;
    this.loading = false;
    this.migrating = false;
    this.error = null;
  }
}

export const settingsStore = new SettingsStore();
