import { api, parseAppError, subscribeEvent } from '../api/bridge';
import type { AppError, DownloadProgress, UpdateInfo } from '../types/models';

export class UpdaterStore {
  currentVersion = $state('');
  info = $state<UpdateInfo | null>(null);
  checking = $state(false);
  applying = $state(false);
  progress = $state<DownloadProgress | null>(null);
  error = $state<AppError | null>(null);

  private unsub: (() => void) | null = null;

  async init(): Promise<() => void> {
    this.dispose();
    this.unsub = subscribeEvent('appupdate:progress', (progress) => {
      this.progress = progress;
    });
    try {
      this.currentVersion = await api.getAppVersion();
    } catch (err) {
      this.error = parseAppError(err);
    }
    return () => this.dispose();
  }

  async check(): Promise<UpdateInfo | null> {
    this.checking = true;
    this.error = null;
    try {
      const info = await api.checkForUpdate();
      this.info = info;
      return info;
    } catch (err) {
      this.error = parseAppError(err);
      return null;
    } finally {
      this.checking = false;
    }
  }

  async apply(): Promise<boolean> {
    if (!this.info?.exeUrl || !this.info?.sha256Url) {
      return false;
    }
    this.applying = true;
    this.progress = null;
    this.error = null;
    try {
      await api.applyAppUpdate(this.info.exeUrl, this.info.sha256Url);
      return true;
    } catch (err) {
      this.error = parseAppError(err);
      return false;
    } finally {
      this.applying = false;
    }
  }

  dispose(): void {
    this.unsub?.();
    this.unsub = null;
  }

  reset(): void {
    this.dispose();
    this.currentVersion = '';
    this.info = null;
    this.checking = false;
    this.applying = false;
    this.progress = null;
    this.error = null;
  }
}

export const updaterStore = new UpdaterStore();
