import { api, parseAppError, subscribeEvent } from '../api/bridge';
import type {
  AppError,
  DownloadProgress,
  GameState,
  MergedModItem,
  ModOpEvent,
  PendingDialog,
  UpdateAllResult,
  VerifyResult
} from '../types/models';
import { catalogStore } from './catalog.svelte';

function asStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === 'string');
}

function asString(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function verifyKey(gameId: string, modId: string): string {
  return `${gameId}:${modId}`;
}

export class ModsStore {
  gameStates = $state<Record<string, GameState>>({});
  activeDownloads = $state<Record<string, DownloadProgress>>({});
  activeOps = $state<Record<string, ModOpEvent>>({});
  busyMods = $state<Record<string, boolean>>({});
  pendingDialog = $state<PendingDialog | null>(null);
  verifyResults = $state<Record<string, VerifyResult>>({});
  lastError = $state<AppError | null>(null);

  private unsubs: Array<() => void> = [];
  private onFolderSwitched: (() => void | Promise<void>) | null = null;

  init(): () => void {
    this.dispose();
    this.unsubs = [
      subscribeEvent('download:progress', (progress) => {
        this.activeDownloads[progress.modId] = progress;
      }),
      subscribeEvent('mod:op', (event) => {
        if (event.stage === 'done' || event.stage === 'error') {
          delete this.activeOps[event.modId];
          delete this.activeDownloads[event.modId];
        } else {
          this.activeOps[event.modId] = event;
          if (event.stage !== 'downloading') {
            delete this.activeDownloads[event.modId];
          }
        }
      }),
      subscribeEvent('state:changed', (event) => {
        if (event?.gameId) {
          void this.loadGameState(event.gameId);
        }
      })
    ];
    return () => this.dispose();
  }

  setFolderSwitchedHandler(handler: (() => void | Promise<void>) | null): void {
    this.onFolderSwitched = handler;
  }

  setPendingDialog(dialog: PendingDialog | null): void {
    this.pendingDialog = dialog;
  }

  dismissDialog(): void {
    this.pendingDialog = null;
  }

  clearError(): void {
    this.lastError = null;
  }

  private getModName(gameId: string, modId: string): string {
    const catMod = catalogStore.catalog?.mods.find(
      (m) => m.gameId === gameId && m.id === modId
    );
    if (catMod) return catMod.name;
    return this.gameStates[gameId]?.mods?.[modId]?.name || modId;
  }

  private async withBusy<T>(modId: string, fn: () => Promise<T>): Promise<T> {
    this.busyMods[modId] = true;
    try {
      return await fn();
    } finally {
      delete this.busyMods[modId];
    }
  }

  private clearGameOps(gameId: string, modId?: string): void {
    for (const [id, op] of Object.entries(this.activeOps)) {
      if (op.gameId === gameId) {
        delete this.activeOps[id];
        delete this.activeDownloads[id];
      }
    }
    if (modId && (!this.activeOps[modId] || this.activeOps[modId].gameId === gameId)) {
      delete this.activeOps[modId];
      delete this.activeDownloads[modId];
    }
  }

  private routeError(
    gameId: string,
    modId: string,
    err: unknown,
    context: {
      action?: 'disable' | 'uninstall';
      removeModifiedConfigs?: boolean;
      targetPath?: string | null;
    } = {}
  ): AppError {
    const appErr = parseAppError(err);
    const details = appErr.details ?? {};
    const modName = this.getModName(gameId, modId);

    if (appErr.code === 'ERR_DEPENDENTS') {
      const dependents = asStringArray(details.dependents);
      if (context.action === 'uninstall') {
        this.pendingDialog = {
          kind: 'dependentUninstall',
          gameId,
          modId,
          modName,
          dependents,
          removeModifiedConfigs: Boolean(context.removeModifiedConfigs),
          message: appErr.message
        };
      } else {
        this.pendingDialog = {
          kind: 'dependentDisable',
          gameId,
          modId,
          modName,
          dependents,
          message: appErr.message
        };
      }
      return appErr;
    }

    if (appErr.code === 'ERR_MISSING_DEPS') {
      this.pendingDialog = {
        kind: 'missingDepsEnable',
        gameId,
        modId,
        modName,
        missingDeps: asStringArray(details.missingDeps),
        disabledDeps: asStringArray(details.disabledDeps),
        notInstalledDeps: asStringArray(details.notInstalled),
        message: appErr.message
      };
      return appErr;
    }

    if (appErr.code === 'ERR_CONFLICT') {
      this.pendingDialog = {
        kind: 'conflict',
        gameId,
        modId,
        conflictModId: asString(details.conflictModId),
        path: asString(details.path),
        message: appErr.message
      };
      return appErr;
    }

    if (appErr.code === 'ERR_ENABLED_MODS_EXIST') {
      const targetRoot =
        typeof details.targetRoot === 'string' ? details.targetRoot : (context.targetPath ?? null);
      this.pendingDialog = {
        kind: 'folderSwitch',
        gameId,
        targetPath: targetRoot,
        deployedRoot: asString(details.deployedRoot),
        message: appErr.message
      };
      return appErr;
    }

    this.lastError = appErr;
    return appErr;
  }

  getMergedMods(gameId: string): MergedModItem[] {
    const catalogMods = catalogStore.catalog?.mods.filter((m) => m.gameId === gameId) ?? [];
    const installedMap = this.gameStates[gameId]?.mods ?? {};
    const seen = new Set<string>();
    const items: MergedModItem[] = [];

    for (const catMod of catalogMods) {
      seen.add(catMod.id);
      const installed = installedMap[catMod.id];
      const op = this.activeOps[catMod.id];
      const progress = this.activeDownloads[catMod.id];

      items.push({
        id: catMod.id,
        gameId,
        name: catMod.name,
        summary: catMod.summary,
        description: catMod.description,
        author: catMod.author,
        role: catMod.role,
        tags: catMod.tags ?? [],
        requires: catMod.requires ?? installed?.requires ?? [],
        version: catMod.version,
        installedVersion: installed?.version,
        catalogMod: catMod,
        installed,
        unlisted: false,
        enabled: Boolean(installed?.enabled),
        hasUpdate: installed ? catMod.version !== installed.version : false,
        status: installed ? installed.status || 'ok' : 'not-installed',
        unsupportedStrategy: catMod.unsupportedStrategy,
        busy: Boolean(this.busyMods[catMod.id] || op || progress),
        progress,
        opStage: op?.stage,
        opMessage: op?.message
      });
    }

    for (const installed of Object.values(installedMap)) {
      if (seen.has(installed.id)) continue;
      const op = this.activeOps[installed.id];
      const progress = this.activeDownloads[installed.id];

      items.push({
        id: installed.id,
        gameId,
        name: installed.name || installed.id,
        summary: '',
        role: installed.role,
        tags: [],
        requires: installed.requires ?? [],
        version: installed.version,
        installedVersion: installed.version,
        installed,
        unlisted: true,
        enabled: installed.enabled,
        hasUpdate: false,
        status: installed.status || 'ok',
        unsupportedStrategy: false,
        busy: Boolean(this.busyMods[installed.id] || op || progress),
        progress,
        opStage: op?.stage,
        opMessage: op?.message
      });
    }

    return items;
  }

  async loadGameState(gameId: string): Promise<GameState | null> {
    try {
      const state = await api.getGameState(gameId);
      const normalized: GameState = {
        ...state,
        mods: state?.mods ?? {}
      };
      this.gameStates[gameId] = normalized;
      return normalized;
    } catch (err) {
      this.lastError = parseAppError(err);
      return null;
    }
  }

  async install(gameId: string, modId: string): Promise<boolean> {
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        const res = await api.installMod(gameId, modId);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        if (res.notices && res.notices.length > 0) {
          this.pendingDialog = {
            kind: 'unmanagedNotice',
            gameId,
            modId,
            notices: res.notices
          };
        }
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err);
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async cancel(modId: string): Promise<boolean> {
    try {
      return await api.cancelOperation(modId);
    } catch (err) {
      this.lastError = parseAppError(err);
      return false;
    }
  }

  async toggle(gameId: string, modId: string, enabled: boolean): Promise<boolean> {
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        if (enabled) {
          await api.enableMod(gameId, modId, false);
        } else {
          await api.disableMod(gameId, modId, false);
        }
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err, {
          action: enabled ? undefined : 'disable'
        });
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async confirmCascadeDisable(gameId: string, modId: string): Promise<boolean> {
    this.pendingDialog = null;
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        await api.disableMod(gameId, modId, true);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err, { action: 'disable' });
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async confirmEnableWithDeps(gameId: string, modId: string): Promise<boolean> {
    this.pendingDialog = null;
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        await api.enableMod(gameId, modId, true);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err);
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async update(gameId: string, modId: string): Promise<boolean> {
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        await api.updateMod(gameId, modId);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err);
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async updateAll(gameId: string): Promise<UpdateAllResult | null> {
    this.lastError = null;
    try {
      const res = await api.updateAll(gameId);
      await this.loadGameState(gameId);
      this.clearGameOps(gameId);
      const failedEntries = res.failed ? Object.entries(res.failed) : [];
      if (failedEntries.length === 1) {
        const [modId, err] = failedEntries[0];
        if (err.code === 'ERR_CONFLICT') {
          const details = err.details ?? {};
          this.pendingDialog = {
            kind: 'conflict',
            gameId,
            modId,
            conflictModId: asString(details.conflictModId),
            path: asString(details.path),
            message: err.message
          };
        } else {
          this.lastError = {
            ...err,
            message: `Failed to update ${this.getModName(gameId, modId)}: ${err.message}`
          };
        }
      } else if (failedEntries.length > 1) {
        const summary = failedEntries
          .map(([modId, err]) => `${this.getModName(gameId, modId)}: ${err.message}`)
          .join('; ');
        this.lastError = {
          code: 'ERR_UNKNOWN',
          message: `${failedEntries.length} updates failed — ${summary}`
        };
      }
      return res;
    } catch (err) {
      const appErr = parseAppError(err);
      this.lastError = appErr;
      if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId);
      return null;
    }
  }

  async requestUninstall(gameId: string, modId: string): Promise<void> {
    this.lastError = null;
    let modifiedConfigs: string[] = [];
    await this.withBusy(modId, async () => {
      try {
        const result = await api.verifyModIntegrity(gameId, modId);
        this.verifyResults[verifyKey(gameId, modId)] = result;
        modifiedConfigs = result.modifiedConfigs ?? [];
      } catch {
        // Do not block uninstall if deep verification fails (e.g. vault already missing).
      }
    });

    this.pendingDialog = {
      kind: 'uninstallConfirm',
      gameId,
      modId,
      modName: this.getModName(gameId, modId),
      modifiedConfigs,
      hasModifiedConfigs: modifiedConfigs.length > 0,
      removeModifiedConfigs: false
    };
  }

  async confirmUninstall(
    gameId: string,
    modId: string,
    cascade: boolean,
    removeModifiedConfigs: boolean
  ): Promise<boolean> {
    this.pendingDialog = null;
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        await api.uninstallMod(gameId, modId, cascade, removeModifiedConfigs);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err, {
          action: 'uninstall',
          removeModifiedConfigs
        });
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async verify(gameId: string, modId: string): Promise<VerifyResult | null> {
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        const result = await api.verifyModIntegrity(gameId, modId);
        this.verifyResults[verifyKey(gameId, modId)] = result;
        return result;
      } catch (err) {
        this.lastError = parseAppError(err);
        return null;
      }
    });
  }

  async repair(gameId: string, modId: string): Promise<boolean> {
    this.lastError = null;
    return this.withBusy(modId, async () => {
      try {
        await api.repairMod(gameId, modId);
        await this.loadGameState(gameId);
        this.clearGameOps(gameId, modId);
        return true;
      } catch (err) {
        const appErr = this.routeError(gameId, modId, err);
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, modId);
        return false;
      }
    });
  }

  async disableAllAndSwitchFolder(gameId: string, targetPath: string | null): Promise<boolean> {
    this.pendingDialog = null;
    this.lastError = null;

    let state = await this.loadGameState(gameId);
    if (!state) return false;

    let prevEnabledCount = Infinity;
    while (true) {
      const enabledIds = Object.values(state.mods ?? {})
        .filter((m) => m.enabled)
        .map((m) => m.id);
      if (enabledIds.length === 0) break;
      if (enabledIds.length >= prevEnabledCount) {
        this.lastError = {
          code: 'ERR_UNKNOWN',
          message: 'Failed to disable all enabled mods before switching folder'
        };
        return false;
      }
      prevEnabledCount = enabledIds.length;

      const nextId = enabledIds[0];
      try {
        await this.withBusy(nextId, () => api.disableMod(gameId, nextId, true));
        this.clearGameOps(gameId, nextId);
      } catch (err) {
        const appErr = this.routeError(gameId, nextId, err, { action: 'disable' });
        if (appErr.code !== 'ERR_BUSY') this.clearGameOps(gameId, nextId);
        return false;
      }

      const refreshed = await this.loadGameState(gameId);
      if (!refreshed) return false;
      state = refreshed;
    }

    try {
      if (targetPath === null) {
        await api.resetGameFolder(gameId);
      } else {
        await api.setGameFolder(gameId, targetPath);
      }
      await this.loadGameState(gameId);
      await this.onFolderSwitched?.();
      return true;
    } catch (err) {
      this.routeError(gameId, '', err, { targetPath });
      return false;
    }
  }

  dispose(): void {
    for (const unsub of this.unsubs) {
      unsub();
    }
    this.unsubs = [];
  }

  reset(): void {
    this.dispose();
    this.gameStates = {};
    this.activeDownloads = {};
    this.activeOps = {};
    this.busyMods = {};
    this.pendingDialog = null;
    this.verifyResults = {};
    this.lastError = null;
    this.onFolderSwitched = null;
  }
}

export const modsStore = new ModsStore();
