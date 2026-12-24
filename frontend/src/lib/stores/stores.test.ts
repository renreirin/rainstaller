import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import {
  api,
  parseAppError,
  setApiAdapter,
  resetBridge,
  subscribeEvent
} from '../api/bridge';
import type {
  AppSettings,
  Catalog,
  DownloadProgress,
  GameState,
  ModOpEvent,
  StorageMigrateProgress,
  WailsAppApi,
  WailsEventMap
} from '../types/models';
import { catalogStore } from './catalog.svelte';
import { workspaceStore } from './workspace.svelte';
import { modsStore } from './mods.svelte';
import { settingsStore } from './settings.svelte';
import { updaterStore } from './updater.svelte';

function makeMockApi(overrides: Partial<WailsAppApi> = {}): WailsAppApi {
  return {
    fetchCatalog: vi.fn(),
    getCatalogMeta: vi.fn(),
    detectGameFolder: vi.fn(),
    setGameFolder: vi.fn(),
    resetGameFolder: vi.fn(),
    chooseFolder: vi.fn(),
    openFolder: vi.fn(),
    verifyGameFolder: vi.fn(),
    getGameState: vi.fn(),
    installMod: vi.fn(),
    cancelOperation: vi.fn(),
    enableMod: vi.fn(),
    disableMod: vi.fn(),
    updateMod: vi.fn(),
    updateAll: vi.fn(),
    uninstallMod: vi.fn(),
    verifyModIntegrity: vi.fn(),
    repairMod: vi.fn(),
    getSettings: vi.fn(),
    updateSettings: vi.fn(),
    setVaultRoot: vi.fn(),
    getStorageStats: vi.fn(),
    clearOrphanCache: vi.fn(),
    getAppVersion: vi.fn(),
    checkForUpdate: vi.fn(),
    applyAppUpdate: vi.fn(),
    ...overrides
  };
}

function makeCatalog(): Catalog {
  return {
    schemaVersion: 1,
    catalogId: 'main',
    catalogName: 'Rainstaller Catalog',
    updatedAt: '2026-12-24T00:00:00Z',
    games: [
      {
        id: 'ror2',
        name: 'Risk of Rain 2',
        detect: { steamAppId: 632360, steamFolderName: 'Risk of Rain 2', executable: 'Risk of Rain 2.exe' }
      }
    ],
    mods: [
      {
        id: 'bepinex',
        gameId: 'ror2',
        name: 'BepInExPack',
        summary: 'Plugin framework',
        version: '5.4.2000',
        role: 'framework',
        download: { url: 'https://example.com/bep.zip', filename: 'bep.zip' },
        install: { type: 'zip', targetDir: '.' },
        unsupportedStrategy: false
      },
      {
        id: 'hud',
        gameId: 'ror2',
        name: 'BetterHUD',
        summary: 'HUD tweaks',
        version: '1.2.0',
        requires: ['bepinex'],
        download: { url: 'https://example.com/hud.zip', filename: 'hud.zip' },
        install: { type: 'zip', targetDir: 'BepInEx/plugins' },
        unsupportedStrategy: false
      },
      {
        id: 'qol',
        gameId: 'ror2',
        name: 'QoL Pack',
        summary: 'Minor fixes',
        version: '0.5.0',
        download: { url: 'https://example.com/qol.zip', filename: 'qol.zip' },
        install: { type: 'zip', targetDir: 'BepInEx/plugins' },
        unsupportedStrategy: false
      }
    ]
  };
}

function makeSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    schemaVersion: 1,
    theme: 'light',
    catalogUrl: 'https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json',
    vaultRoot: '',
    gameFolders: {},
    ...overrides
  };
}

function createRuntimeMock() {
  const listeners = new Map<string, Set<(payload: unknown) => void>>();
  const runtime = {
    EventsOn(name: string, cb: (payload: unknown) => void) {
      let set = listeners.get(name);
      if (!set) {
        set = new Set();
        listeners.set(name, set);
      }
      set.add(cb);
      return () => {
        set?.delete(cb);
      };
    }
  };
  const emit = <K extends keyof WailsEventMap>(name: K, payload: WailsEventMap[K]) => {
    for (const cb of listeners.get(name) ?? []) {
      cb(payload);
    }
  };
  return { runtime, emit, listeners };
}

function createMatchMediaMock(initialDark: boolean) {
  let matches = initialDark;
  const listeners = new Set<(event: MediaQueryListEvent) => void>();
  const mq = {
    get matches() {
      return matches;
    },
    media: '(prefers-color-scheme: dark)',
    onchange: null,
    addEventListener: vi.fn((type: string, cb: (event: MediaQueryListEvent) => void) => {
      if (type === 'change') listeners.add(cb);
    }),
    removeEventListener: vi.fn((type: string, cb: (event: MediaQueryListEvent) => void) => {
      if (type === 'change') listeners.delete(cb);
    }),
    dispatch(dark: boolean) {
      matches = dark;
      const ev = { matches: dark, media: mq.media } as MediaQueryListEvent;
      for (const cb of listeners) cb(ev);
    },
    listenerCount: () => listeners.size
  };
  return mq;
}

describe('bridge', () => {
  afterEach(() => {
    resetBridge();
    delete (window as { runtime?: unknown }).runtime;
  });

  it('parseAppError decodes RAINSTALLER_ERR JSON envelope into typed AppError', () => {
    const raw =
      'RAINSTALLER_ERR:{"code":"ERR_DEPENDENTS","message":"Mods depend on this","details":{"modId":"bepinex","dependents":["hud"]}}';
    expect(parseAppError(raw)).toEqual({
      code: 'ERR_DEPENDENTS',
      message: 'Mods depend on this',
      details: { modId: 'bepinex', dependents: ['hud'] }
    });

    const wrapped = new Error(
      'invoke failed: RAINSTALLER_ERR:{"code":"ERR_CONFLICT","message":"File exists","details":{"conflictModId":"a","path":"BepInEx/plugins/x.dll"}}'
    );
    expect(parseAppError(wrapped)).toEqual({
      code: 'ERR_CONFLICT',
      message: 'File exists',
      details: { conflictModId: 'a', path: 'BepInEx/plugins/x.dll' }
    });

    expect(parseAppError('network timeout')).toEqual({
      code: 'ERR_UNKNOWN',
      message: 'network timeout'
    });
  });

  it('subscribeEvent handles missing window.runtime safely and unsubscribes when present', () => {
    const unsubMissing = subscribeEvent('catalog:source', vi.fn());
    expect(() => unsubMissing()).not.toThrow();

    const rt = createRuntimeMock();
    (window as { runtime?: unknown }).runtime = rt.runtime;
    const cb = vi.fn();
    const unsub = subscribeEvent('catalog:source', cb);
    rt.emit('catalog:source', 'remote');
    expect(cb).toHaveBeenCalledWith('remote');
    unsub();
    rt.emit('catalog:source', 'cache');
    expect(cb).toHaveBeenCalledTimes(1);
  });

  it('api normalizes rejected adapter errors through parseAppError', async () => {
    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockRejectedValue(
          'RAINSTALLER_ERR:{"code":"ERR_SCHEMA_UNSUPPORTED","message":"Update required"}'
        )
      })
    );
    await expect(api.fetchCatalog(false)).rejects.toEqual({
      code: 'ERR_SCHEMA_UNSUPPORTED',
      message: 'Update required'
    });
  });
});

describe('catalogStore', () => {
  beforeEach(() => {
    catalogStore.reset();
    resetBridge();
  });

  it('catalogStore falls back to cached catalog with offline banner and preserves cache on error', async () => {
    const cat = makeCatalog();
    const fetchCatalog = vi
      .fn()
      .mockResolvedValueOnce({
        catalog: cat,
        source: 'cache',
        offlineError: 'dial tcp: no such host'
      })
      .mockRejectedValueOnce('RAINSTALLER_ERR:{"code":"ERR_SCHEMA_UNSUPPORTED","message":"Schema v2 unsupported"}');

    setApiAdapter(makeMockApi({ fetchCatalog }));

    await catalogStore.load(false);
    expect(catalogStore.catalog).toEqual(cat);
    expect(catalogStore.source).toBe('cache');
    expect(catalogStore.offlineError).toBe('dial tcp: no such host');
    expect(catalogStore.schemaError).toBeNull();

    await catalogStore.load(true);
    expect(catalogStore.catalog).toEqual(cat);
    expect(catalogStore.source).toBe('cache');
    expect(catalogStore.schemaError).toBe('Schema v2 unsupported');
  });

  it('clears cached catalog when fetchCatalog returns source none with null catalog', async () => {
    const cat = makeCatalog();
    const fetchCatalog = vi
      .fn()
      .mockResolvedValueOnce({ catalog: cat, source: 'remote' })
      .mockResolvedValueOnce({
        catalog: null,
        source: 'none',
        offlineError: 'Catalog unavailable'
      });

    setApiAdapter(makeMockApi({ fetchCatalog }));

    await catalogStore.load(false);
    expect(catalogStore.catalog).toEqual(cat);
    expect(catalogStore.source).toBe('remote');

    await catalogStore.load(true);
    expect(catalogStore.catalog).toBeNull();
    expect(catalogStore.source).toBe('none');
    expect(catalogStore.offlineError).toBe('Catalog unavailable');
  });
});

describe('workspaceStore', () => {
  beforeEach(() => {
    workspaceStore.reset();
  });

  it('manages navigation, filters, search, and closes drawer on game switch', () => {
    workspaceStore.selectGame('ror2');
    workspaceStore.setFilter('installed');
    workspaceStore.setSearchQuery('hud');
    workspaceStore.openDrawer('hud');
    expect(workspaceStore.view).toBe('game');
    expect(workspaceStore.drawerModId).toBe('hud');

    workspaceStore.openSettings();
    expect(workspaceStore.view).toBe('settings');

    workspaceStore.selectGame('valheim');
    expect(workspaceStore.view).toBe('game');
    expect(workspaceStore.selectedGameId).toBe('valheim');
    expect(workspaceStore.drawerModId).toBeNull();
  });
});

describe('modsStore', () => {
  let rt: ReturnType<typeof createRuntimeMock>;

  beforeEach(() => {
    rt = createRuntimeMock();
    (window as { runtime?: unknown }).runtime = rt.runtime;
    catalogStore.reset();
    modsStore.reset();
    resetBridge();
  });

  afterEach(() => {
    modsStore.dispose();
    delete (window as { runtime?: unknown }).runtime;
  });

  it('modsStore.getMergedMods unions catalog and state, marks unlisted mods, and detects non-SemVer updates via string inequality', async () => {
    const cat = makeCatalog();
    const state: GameState = {
      deployedRoot: 'C:\\Games\\RoR2',
      mods: {
        bepinex: {
          id: 'bepinex',
          gameId: 'ror2',
          name: 'BepInExPack',
          version: '5.4.2100',
          enabled: true,
          status: 'ok',
          files: []
        },
        legacy: {
          id: 'legacy',
          gameId: 'ror2',
          name: 'LegacyMod',
          version: '0.1.0',
          enabled: false,
          status: 'drifted',
          files: []
        }
      }
    };

    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockResolvedValue({ catalog: cat, source: 'remote' }),
        getGameState: vi.fn().mockResolvedValue(state)
      })
    );

    modsStore.init();
    await catalogStore.load(false);
    await modsStore.loadGameState('ror2');

    const progress: DownloadProgress = {
      modId: 'hud',
      bytesDownloaded: 50,
      totalBytes: 100,
      percent: 50,
      speedBytesPerSec: 10,
      etaSeconds: 5
    };
    const op: ModOpEvent = {
      gameId: 'ror2',
      modId: 'hud',
      stage: 'downloading',
      percent: 50,
      message: 'Downloading hud'
    };
    rt.emit('download:progress', progress);
    rt.emit('mod:op', op);

    const merged = modsStore.getMergedMods('ror2');
    expect(merged).toHaveLength(4);

    const bep = merged.find((m) => m.id === 'bepinex')!;
    expect(bep.unlisted).toBe(false);
    expect(bep.enabled).toBe(true);
    expect(bep.hasUpdate).toBe(true);
    expect(bep.status).toBe('ok');

    const hud = merged.find((m) => m.id === 'hud')!;
    expect(hud.busy).toBe(true);
    expect(hud.progress?.percent).toBe(50);
    expect(hud.opStage).toBe('downloading');
    expect(hud.status).toBe('not-installed');

    const legacy = merged.find((m) => m.id === 'legacy')!;
    expect(legacy.unlisted).toBe(true);
    expect(legacy.hasUpdate).toBe(false);
    expect(legacy.status).toBe('drifted');

    rt.emit('mod:op', { gameId: 'ror2', modId: 'hud', stage: 'done', percent: 100, message: 'Done' });
    const hudAfter = modsStore.getMergedMods('ror2').find((m) => m.id === 'hud')!;
    expect(hudAfter.busy).toBe(false);
    expect(hudAfter.progress).toBeUndefined();
  });

  it('modsStore routes ERR_DEPENDENTS, ERR_MISSING_DEPS, ERR_CONFLICT, ERR_ENABLED_MODS_EXIST, and notices into PendingDialog state', async () => {
    const emptyState: GameState = { mods: {} };
    const installMod = vi
      .fn()
      .mockRejectedValueOnce(
        'RAINSTALLER_ERR:{"code":"ERR_CONFLICT","message":"Conflict on a.dll","details":{"modId":"qol","conflictModId":"hud","path":"BepInEx/plugins/a.dll"}}'
      )
      .mockRejectedValueOnce(
        'RAINSTALLER_ERR:{"code":"ERR_ENABLED_MODS_EXIST","message":"Disable enabled mods first","details":{"gameId":"ror2","deployedRoot":"C:\\\\Old","targetRoot":"C:\\\\New"}}'
      )
      .mockResolvedValueOnce({
        installed: ['bepinex'],
        notices: ['Detected existing unmanaged BepInEx files']
      });

    const disableMod = vi.fn().mockRejectedValueOnce(
      'RAINSTALLER_ERR:{"code":"ERR_DEPENDENTS","message":"Used by hud","details":{"modId":"bepinex","dependents":["hud"]}}'
    );
    const enableMod = vi.fn().mockRejectedValueOnce(
      'RAINSTALLER_ERR:{"code":"ERR_MISSING_DEPS","message":"Enable bepinex first","details":{"modId":"hud","missingDeps":["bepinex"],"disabledDeps":["bepinex"],"notInstalled":[]}}'
    );

    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockResolvedValue({ catalog: makeCatalog(), source: 'remote' }),
        getGameState: vi.fn().mockResolvedValue(emptyState),
        installMod,
        disableMod,
        enableMod
      })
    );
    await catalogStore.load(false);

    await modsStore.install('ror2', 'qol');
    expect(modsStore.pendingDialog).toEqual({
      kind: 'conflict',
      gameId: 'ror2',
      modId: 'qol',
      conflictModId: 'hud',
      path: 'BepInEx/plugins/a.dll',
      message: 'Conflict on a.dll'
    });

    await modsStore.install('ror2', 'qol');
    expect(modsStore.pendingDialog).toEqual({
      kind: 'folderSwitch',
      gameId: 'ror2',
      targetPath: 'C:\\New',
      deployedRoot: 'C:\\Old',
      message: 'Disable enabled mods first'
    });

    await modsStore.install('ror2', 'bepinex');
    expect(modsStore.pendingDialog).toEqual({
      kind: 'unmanagedNotice',
      gameId: 'ror2',
      modId: 'bepinex',
      notices: ['Detected existing unmanaged BepInEx files']
    });

    await modsStore.toggle('ror2', 'bepinex', false);
    expect(modsStore.pendingDialog).toEqual({
      kind: 'dependentDisable',
      gameId: 'ror2',
      modId: 'bepinex',
      modName: 'BepInExPack',
      dependents: ['hud'],
      message: 'Used by hud'
    });

    await modsStore.toggle('ror2', 'hud', true);
    expect(modsStore.pendingDialog).toEqual({
      kind: 'missingDepsEnable',
      gameId: 'ror2',
      modId: 'hud',
      modName: 'BetterHUD',
      missingDeps: ['bepinex'],
      disabledDeps: ['bepinex'],
      notInstalledDeps: [],
      message: 'Enable bepinex first'
    });
  });

  it('requestUninstall inspects modified configs and confirmUninstall preserves removeModifiedConfigs on ERR_DEPENDENTS', async () => {
    const uninstallMod = vi.fn().mockRejectedValueOnce(
      'RAINSTALLER_ERR:{"code":"ERR_DEPENDENTS","message":"Dependents installed","details":{"modId":"bepinex","dependents":["hud"]}}'
    );
    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockResolvedValue({ catalog: makeCatalog(), source: 'remote' }),
        verifyModIntegrity: vi.fn().mockResolvedValue({
          ok: true,
          vaultMissing: false,
          modifiedConfigs: ['BepInEx/config/BepInEx.cfg']
        }),
        uninstallMod
      })
    );
    await catalogStore.load(false);

    await modsStore.requestUninstall('ror2', 'bepinex');
    expect(modsStore.pendingDialog).toEqual({
      kind: 'uninstallConfirm',
      gameId: 'ror2',
      modId: 'bepinex',
      modName: 'BepInExPack',
      modifiedConfigs: ['BepInEx/config/BepInEx.cfg'],
      hasModifiedConfigs: true,
      removeModifiedConfigs: false
    });

    await modsStore.confirmUninstall('ror2', 'bepinex', false, true);
    expect(modsStore.pendingDialog).toEqual({
      kind: 'dependentUninstall',
      gameId: 'ror2',
      modId: 'bepinex',
      modName: 'BepInExPack',
      dependents: ['hud'],
      removeModifiedConfigs: true,
      message: 'Dependents installed'
    });
  });

  it('disableAllAndSwitchFolder disables all enabled mods then switches or resets folder', async () => {
    let bepEnabled = true;
    let qolEnabled = true;
    const getGameState = vi.fn(async (): Promise<GameState> => ({
      deployedRoot: 'C:\\Old',
      mods: {
        bepinex: { id: 'bepinex', gameId: 'ror2', version: '5.4.2000', enabled: bepEnabled, files: [] },
        qol: { id: 'qol', gameId: 'ror2', version: '0.5.0', enabled: qolEnabled, files: [] }
      }
    }));
    const disableMod = vi.fn(async (_gameId: string, modId: string, cascade: boolean) => {
      expect(cascade).toBe(true);
      if (modId === 'bepinex') bepEnabled = false;
      if (modId === 'qol') qolEnabled = false;
      return [modId];
    });
    const setGameFolder = vi.fn().mockResolvedValue(undefined);
    const resetGameFolder = vi.fn().mockResolvedValue(undefined);

    setApiAdapter(makeMockApi({ getGameState, disableMod, setGameFolder, resetGameFolder }));

    await modsStore.loadGameState('ror2');
    await modsStore.disableAllAndSwitchFolder('ror2', 'C:\\New');
    expect(disableMod).toHaveBeenCalledTimes(2);
    expect(setGameFolder).toHaveBeenCalledWith('ror2', 'C:\\New');

    bepEnabled = true;
    await modsStore.loadGameState('ror2');
    await modsStore.disableAllAndSwitchFolder('ror2', null);
    expect(resetGameFolder).toHaveBeenCalledWith('ror2');
  });

  it('clears activeOps and activeDownloads for dependencies and parent on settle without touching other games', async () => {
    const emptyState: GameState = { mods: {} };
    const installMod = vi.fn(async () => {
      rt.emit('mod:op', {
        gameId: 'valheim',
        modId: 'bepinex-vh',
        stage: 'downloading',
        percent: 25,
        message: 'Downloading Valheim dep'
      });
      rt.emit('download:progress', {
        modId: 'bepinex-vh',
        bytesDownloaded: 25,
        totalBytes: 100,
        percent: 25,
        speedBytesPerSec: 10,
        etaSeconds: 7
      });
      rt.emit('mod:op', {
        gameId: 'ror2',
        modId: 'hud',
        stage: 'resolving',
        percent: 0,
        message: 'Resolving'
      });
      rt.emit('mod:op', {
        gameId: 'ror2',
        modId: 'bepinex',
        stage: 'downloading',
        percent: 50,
        message: 'Downloading dep'
      });
      rt.emit('download:progress', {
        modId: 'bepinex',
        bytesDownloaded: 50,
        totalBytes: 100,
        percent: 50,
        speedBytesPerSec: 20,
        etaSeconds: 2
      });
      rt.emit('mod:op', {
        gameId: 'ror2',
        modId: 'bepinex',
        stage: 'deploying',
        percent: 80,
        message: 'Deploying dep'
      });
      rt.emit('mod:op', {
        gameId: 'ror2',
        modId: 'hud',
        stage: 'done',
        percent: 100,
        message: 'Install complete'
      });
      return { installed: ['bepinex', 'hud'] };
    });

    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockResolvedValue({ catalog: makeCatalog(), source: 'remote' }),
        getGameState: vi.fn().mockResolvedValue(emptyState),
        installMod
      })
    );

    modsStore.init();
    await catalogStore.load(false);
    const ok = await modsStore.install('ror2', 'hud');
    expect(ok).toBe(true);

    const merged = modsStore.getMergedMods('ror2');
    const bep = merged.find((m) => m.id === 'bepinex')!;
    const hud = merged.find((m) => m.id === 'hud')!;
    expect(bep.busy).toBe(false);
    expect(hud.busy).toBe(false);
    expect(modsStore.activeOps.bepinex).toBeUndefined();
    expect(modsStore.activeDownloads.bepinex).toBeUndefined();
    expect(modsStore.activeOps.hud).toBeUndefined();
    expect(modsStore.activeDownloads.hud).toBeUndefined();

    expect(modsStore.activeOps['bepinex-vh']).toBeDefined();
    expect(modsStore.activeDownloads['bepinex-vh']).toBeDefined();
  });

  it('clears stuck parent/dep ops on non-ERR_BUSY failure and preserves ops on ERR_BUSY', async () => {
    const emptyState: GameState = { mods: {} };
    const installMod = vi
      .fn()
      .mockImplementationOnce(async () => {
        rt.emit('mod:op', {
          gameId: 'ror2',
          modId: 'hud',
          stage: 'resolving',
          percent: 0,
          message: 'Resolving'
        });
        rt.emit('mod:op', {
          gameId: 'ror2',
          modId: 'bepinex',
          stage: 'downloading',
          percent: 40,
          message: 'Downloading dep'
        });
        rt.emit('download:progress', {
          modId: 'bepinex',
          bytesDownloaded: 40,
          totalBytes: 100,
          percent: 40,
          speedBytesPerSec: 10,
          etaSeconds: 6
        });
        rt.emit('mod:op', {
          gameId: 'ror2',
          modId: 'bepinex',
          stage: 'error',
          percent: 40,
          message: 'Staging failed'
        });
        throw new Error('state commit failed');
      })
      .mockImplementationOnce(async () => {
        throw 'RAINSTALLER_ERR:{"code":"ERR_BUSY","message":"Another operation is running"}';
      });

    const updateMod = vi.fn().mockImplementationOnce(async () => {
      rt.emit('mod:op', {
        gameId: 'ror2',
        modId: 'qol',
        stage: 'updating',
        percent: 50,
        message: 'Updating qol'
      });
      throw new Error('state save error without terminal event');
    });

    setApiAdapter(
      makeMockApi({
        fetchCatalog: vi.fn().mockResolvedValue({ catalog: makeCatalog(), source: 'remote' }),
        getGameState: vi.fn().mockResolvedValue(emptyState),
        installMod,
        updateMod
      })
    );

    modsStore.init();
    await catalogStore.load(false);

    expect(await modsStore.install('ror2', 'hud')).toBe(false);
    expect(modsStore.activeOps.hud).toBeUndefined();
    expect(modsStore.activeOps.bepinex).toBeUndefined();
    expect(modsStore.activeDownloads.bepinex).toBeUndefined();
    expect(modsStore.getMergedMods('ror2').find((m) => m.id === 'hud')?.busy).toBe(false);
    expect(modsStore.getMergedMods('ror2').find((m) => m.id === 'bepinex')?.busy).toBe(false);

    expect(await modsStore.update('ror2', 'qol')).toBe(false);
    expect(modsStore.activeOps.qol).toBeUndefined();

    // Active op must remain visible when a second action fails with ERR_BUSY.
    rt.emit('mod:op', {
      gameId: 'ror2',
      modId: 'bepinex',
      stage: 'downloading',
      percent: 10,
      message: 'Still downloading'
    });
    rt.emit('download:progress', {
      modId: 'bepinex',
      bytesDownloaded: 10,
      totalBytes: 100,
      percent: 10,
      speedBytesPerSec: 10,
      etaSeconds: 9
    });
    expect(await modsStore.install('ror2', 'hud')).toBe(false);
    expect(modsStore.activeOps.bepinex).toBeDefined();
    expect(modsStore.activeDownloads.bepinex).toBeDefined();
  });

  it('clears activeDownloads when mod:op leaves downloading stage while preserving activeOps', () => {
    modsStore.init();
    rt.emit('download:progress', {
      modId: 'hud',
      bytesDownloaded: 100,
      totalBytes: 100,
      percent: 100,
      speedBytesPerSec: 250,
      etaSeconds: 0
    });
    rt.emit('mod:op', {
      gameId: 'ror2',
      modId: 'hud',
      stage: 'deploying',
      percent: 85,
      message: 'Deploying…'
    });

    expect(modsStore.activeDownloads.hud).toBeUndefined();
    expect(modsStore.activeOps.hud).toMatchObject({ stage: 'deploying', message: 'Deploying…' });
  });

  it('updateAll surfaces per-mod failures in lastError and routes a single ERR_CONFLICT to pendingDialog', async () => {
    const updateAll = vi
      .fn()
      .mockResolvedValueOnce({
        updated: ['bepinex'],
        failed: {
          hud: { code: 'ERR_SHA256_MISMATCH', message: 'Checksum mismatch' },
          qol: { code: 'ERR_VALIDATION', message: 'Bad archive' }
        }
      })
      .mockResolvedValueOnce({
        updated: [],
        failed: {
          hud: {
            code: 'ERR_CONFLICT',
            message: 'File conflict',
            details: { conflictModId: 'other', path: 'BepInEx/plugins/hud.dll' }
          }
        }
      });

    setApiAdapter(
      makeMockApi({
        getGameState: vi.fn().mockResolvedValue({ mods: {} }),
        updateAll
      })
    );
    catalogStore.catalog = makeCatalog();

    await modsStore.updateAll('ror2');
    expect(modsStore.lastError?.message).toContain('2 updates failed');
    expect(modsStore.lastError?.message).toContain('BetterHUD');
    expect(modsStore.lastError?.message).toContain('Checksum mismatch');
    expect(modsStore.lastError?.message).toContain('QoL Pack');
    expect(modsStore.lastError?.message).toContain('Bad archive');

    await modsStore.updateAll('ror2');
    expect(modsStore.pendingDialog).toEqual({
      kind: 'conflict',
      gameId: 'ror2',
      modId: 'hud',
      conflictModId: 'other',
      path: 'BepInEx/plugins/hud.dll',
      message: 'File conflict'
    });
  });
});

describe('settingsStore', () => {
  const originalMatchMedia = window.matchMedia;
  let mq: ReturnType<typeof createMatchMediaMock>;
  let rt: ReturnType<typeof createRuntimeMock>;

  beforeEach(() => {
    mq = createMatchMediaMock(false);
    window.matchMedia = vi.fn(() => mq as unknown as MediaQueryList);
    rt = createRuntimeMock();
    (window as { runtime?: unknown }).runtime = rt.runtime;
    localStorage.clear();
    document.documentElement.dataset.theme = 'light';
    document.documentElement.style.colorScheme = 'light';
    settingsStore.reset();
    modsStore.reset();
    resetBridge();
  });

  afterEach(() => {
    settingsStore.dispose();
    window.matchMedia = originalMatchMedia;
    delete (window as { runtime?: unknown }).runtime;
  });

  it('settingsStore applies data-theme for light, dark, and system preference', async () => {
    setApiAdapter(
      makeMockApi({
        updateSettings: vi.fn(async (patch) => makeSettings({ theme: patch.theme ?? 'light' }))
      })
    );

    await settingsStore.setTheme('dark');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.documentElement.style.colorScheme).toBe('dark');
    expect(localStorage.getItem('rainstaller.theme')).toBe('dark');

    await settingsStore.setTheme('system');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(localStorage.getItem('rainstaller.theme')).toBe('system');
    expect(mq.listenerCount()).toBe(1);

    mq.dispatch(true);
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.documentElement.style.colorScheme).toBe('dark');

    await settingsStore.setTheme('light');
    expect(document.documentElement.dataset.theme).toBe('light');
    expect(mq.listenerCount()).toBe(0);
  });

  it('catches ERR_ENABLED_MODS_EXIST on setGameFolder and resetGameFolder and opens folderSwitch dialog', async () => {
    setApiAdapter(
      makeMockApi({
        setGameFolder: vi.fn().mockRejectedValue(
          'RAINSTALLER_ERR:{"code":"ERR_ENABLED_MODS_EXIST","message":"Disable first","details":{"gameId":"ror2","deployedRoot":"C:\\\\Old","targetRoot":"C:\\\\New"}}'
        ),
        resetGameFolder: vi.fn().mockRejectedValue(
          'RAINSTALLER_ERR:{"code":"ERR_ENABLED_MODS_EXIST","message":"Disable before reset","details":{"gameId":"ror2","deployedRoot":"C:\\\\Old"}}'
        )
      })
    );

    const okSet = await settingsStore.setGameFolder('ror2', 'C:\\New');
    expect(okSet).toBe(false);
    expect(modsStore.pendingDialog).toEqual({
      kind: 'folderSwitch',
      gameId: 'ror2',
      targetPath: 'C:\\New',
      deployedRoot: 'C:\\Old',
      message: 'Disable first'
    });

    const okReset = await settingsStore.resetGameFolder('ror2');
    expect(okReset).toBe(false);
    expect(modsStore.pendingDialog).toEqual({
      kind: 'folderSwitch',
      gameId: 'ror2',
      targetPath: null,
      deployedRoot: 'C:\\Old',
      message: 'Disable before reset'
    });
  });

  it('tracks storage:migrate progress during setVaultRoot', async () => {
    const migrate: StorageMigrateProgress = {
      stage: 'copying',
      filesCopied: 2,
      totalFiles: 4,
      bytesCopied: 200,
      totalBytes: 400,
      percent: 50
    };
    setApiAdapter(
      makeMockApi({
        getSettings: vi.fn().mockResolvedValue(makeSettings({ vaultRoot: 'D:\\Vault' })),
        setVaultRoot: vi.fn(async () => {
          rt.emit('storage:migrate', migrate);
        }),
        getStorageStats: vi.fn().mockResolvedValue({
          vaultBytes: 400,
          backupBytes: 100,
          orphanBytes: 0,
          vaultRoot: 'D:\\Vault'
        })
      })
    );

    settingsStore.init();
    await settingsStore.setVaultRoot('D:\\Vault');
    expect(settingsStore.settings.vaultRoot).toBe('D:\\Vault');
    expect(settingsStore.storageStats?.vaultRoot).toBe('D:\\Vault');
    expect(settingsStore.migrateProgress?.percent).toBe(50);
  });
});

describe('updaterStore', () => {
  let rt: ReturnType<typeof createRuntimeMock>;

  beforeEach(() => {
    rt = createRuntimeMock();
    (window as { runtime?: unknown }).runtime = rt.runtime;
    updaterStore.reset();
    resetBridge();
  });

  afterEach(() => {
    updaterStore.dispose();
    delete (window as { runtime?: unknown }).runtime;
  });

  it('loads version, checks update, tracks progress, and applies update', async () => {
    const applyAppUpdate = vi.fn(async () => {
      rt.emit('appupdate:progress', {
        modId: 'app',
        bytesDownloaded: 1024,
        totalBytes: 2048,
        percent: 50,
        speedBytesPerSec: 512,
        etaSeconds: 2
      });
    });

    setApiAdapter(
      makeMockApi({
        getAppVersion: vi.fn().mockResolvedValue('0.1.0'),
        checkForUpdate: vi.fn().mockResolvedValue({
          currentVersion: '0.1.0',
          latestVersion: '0.2.0',
          hasUpdate: true,
          releaseUrl: 'https://github.com/renreirin/Rainstaller/releases/tag/v0.2.0',
          notes: 'Release notes',
          exeUrl: 'https://github.com/renreirin/Rainstaller/releases/download/v0.2.0/Rainstaller.exe',
          sha256Url: 'https://github.com/renreirin/Rainstaller/releases/download/v0.2.0/Rainstaller.exe.sha256',
          publishedAt: '2026-12-24T00:00:00Z'
        }),
        applyAppUpdate
      })
    );

    await updaterStore.init();
    expect(updaterStore.currentVersion).toBe('0.1.0');

    await updaterStore.check();
    expect(updaterStore.info?.hasUpdate).toBe(true);

    await updaterStore.apply();
    expect(applyAppUpdate).toHaveBeenCalledWith(
      'https://github.com/renreirin/Rainstaller/releases/download/v0.2.0/Rainstaller.exe',
      'https://github.com/renreirin/Rainstaller/releases/download/v0.2.0/Rainstaller.exe.sha256'
    );
    expect(updaterStore.progress?.percent).toBe(50);
  });
});
