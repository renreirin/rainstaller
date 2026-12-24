import { describe, it, expect, vi, beforeEach, afterEach, beforeAll, afterAll } from 'vitest';
import { render, fireEvent, waitFor } from '@testing-library/svelte';
import App from './App.svelte';
import { setApiAdapter, resetBridge } from './lib/api/bridge';
import { catalogStore } from './lib/stores/catalog.svelte';
import { workspaceStore } from './lib/stores/workspace.svelte';
import { modsStore } from './lib/stores/mods.svelte';
import { settingsStore } from './lib/stores/settings.svelte';
import { updaterStore } from './lib/stores/updater.svelte';
import type { Catalog, WailsAppApi } from './lib/types/models';

const sampleCatalog: Catalog = {
  schemaVersion: 1,
  catalogId: 'main',
  catalogName: 'Rainstaller Catalog',
  updatedAt: '2026-12-24T00:00:00Z',
  games: [
    {
      id: 'gtfo',
      name: 'GTFO',
      detect: { steamAppId: 493520, steamFolderName: 'GTFO', executable: 'GTFO.exe' }
    },
    {
      id: 'repo',
      name: 'R.E.P.O.',
      detect: { steamAppId: 3241660, steamFolderName: 'REPO', executable: 'REPO.exe' }
    }
  ],
  mods: [
    {
      id: 'gtfo-bepinex',
      gameId: 'gtfo',
      name: 'BepInExPack',
      summary: 'Core Unity framework',
      version: '3.2.2',
      role: 'framework',
      download: { url: 'https://cdn.example.com/bep.zip', filename: 'bep.zip' },
      install: { type: 'zip', targetDir: '.' },
      unsupportedStrategy: false
    },
    {
      id: 'repo-hud',
      gameId: 'repo',
      name: 'RepoHUD',
      summary: 'Minimal HUD overlay',
      version: '1.0.0',
      download: { url: 'https://cdn.example.com/repohud.zip', filename: 'repohud.zip' },
      install: { type: 'zip', targetDir: 'BepInEx/plugins' },
      unsupportedStrategy: false
    }
  ]
};

function makeApi(overrides: Partial<WailsAppApi> = {}): WailsAppApi {
  return {
    fetchCatalog: vi.fn().mockResolvedValue({ catalog: sampleCatalog, source: 'remote' }),
    getCatalogMeta: vi.fn().mockResolvedValue({
      source: 'remote',
      url: 'https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json',
      gameCount: 2,
      modCount: 2
    }),
    detectGameFolder: vi.fn().mockResolvedValue({
      path: 'C:\\Steam\\steamapps\\common\\GTFO',
      verified: true,
      source: 'appmanifest'
    }),
    setGameFolder: vi.fn().mockResolvedValue(undefined),
    resetGameFolder: vi.fn().mockResolvedValue(undefined),
    chooseFolder: vi.fn().mockResolvedValue(''),
    openFolder: vi.fn().mockResolvedValue(undefined),
    verifyGameFolder: vi.fn().mockResolvedValue(true),
    getGameState: vi.fn().mockResolvedValue({ mods: {} }),
    installMod: vi.fn().mockResolvedValue({ installed: [] }),
    cancelOperation: vi.fn().mockResolvedValue(true),
    enableMod: vi.fn().mockResolvedValue([]),
    disableMod: vi.fn().mockResolvedValue([]),
    updateMod: vi.fn().mockResolvedValue(undefined),
    updateAll: vi.fn().mockResolvedValue({ updated: [] }),
    uninstallMod: vi.fn().mockResolvedValue([]),
    verifyModIntegrity: vi.fn().mockResolvedValue({ ok: true, vaultMissing: false }),
    repairMod: vi.fn().mockResolvedValue(undefined),
    getSettings: vi.fn().mockResolvedValue({
      schemaVersion: 1,
      theme: 'light',
      catalogUrl: 'https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json',
      vaultRoot: '',
      gameFolders: {}
    }),
    updateSettings: vi.fn().mockImplementation(async (patch) => ({
      schemaVersion: 1,
      theme: patch.theme ?? 'light',
      catalogUrl:
        patch.catalogUrl ??
        'https://cdn.jsdelivr.net/gh/renreirin/Rainstaller-catalog@main/catalog.json',
      vaultRoot: '',
      gameFolders: {}
    })),
    setVaultRoot: vi.fn().mockResolvedValue(undefined),
    getStorageStats: vi.fn().mockResolvedValue({
      vaultBytes: 1024 * 1024,
      backupBytes: 2048,
      orphanBytes: 4096,
      vaultRoot: 'C:\\Users\\ren\\AppData\\Roaming\\Rainstaller\\vault'
    }),
    clearOrphanCache: vi.fn().mockResolvedValue(4096),
    getAppVersion: vi.fn().mockResolvedValue('0.1.0'),
    checkForUpdate: vi.fn().mockResolvedValue({
      currentVersion: '0.1.0',
      latestVersion: '0.1.0',
      hasUpdate: false,
      releaseUrl: '',
      notes: '',
      exeUrl: '',
      sha256Url: '',
      publishedAt: ''
    }),
    applyAppUpdate: vi.fn().mockResolvedValue(undefined),
    ...overrides
  };
}

describe('App', () => {
  let addedGetAnimations = false;

  beforeAll(() => {
    if (typeof Element !== 'undefined' && typeof Element.prototype.getAnimations !== 'function') {
      Element.prototype.getAnimations = () => [];
      addedGetAnimations = true;
    }
  });

  afterAll(() => {
    if (addedGetAnimations) {
      delete (Element.prototype as { getAnimations?: unknown }).getAnimations;
    }
  });

  beforeEach(() => {
    catalogStore.reset();
    workspaceStore.reset();
    modsStore.reset();
    settingsStore.reset();
    updaterStore.reset();
    resetBridge();
  });

  afterEach(() => {
    catalogStore.reset();
    workspaceStore.reset();
    modsStore.reset();
    settingsStore.reset();
    updaterStore.reset();
    resetBridge();
    vi.restoreAllMocks();
  });

  it('renders calm empty offline state with Retry button when catalog source is none', async () => {
    const mockApi = makeApi({
      fetchCatalog: vi.fn().mockResolvedValue({
        catalog: null,
        source: 'none',
        offlineError: 'Network unreachable'
      })
    });
    setApiAdapter(mockApi);

    const { getByText, getByRole, queryByText } = render(App);

    await waitFor(() => expect(getByText(/No catalog available/i)).toBeInTheDocument());
    expect(getByText(/Network unreachable/i)).toBeInTheDocument();
    expect(queryByText('BepInExPack')).not.toBeInTheDocument();

    const retryBtn = getByRole('button', { name: /Retry/i });
    await fireEvent.click(retryBtn);
    await waitFor(() => expect(mockApi.fetchCatalog).toHaveBeenCalledWith(true));
  });

  it('renders offline cache banner when catalog source is cache', async () => {
    const mockApi = makeApi({
      fetchCatalog: vi.fn().mockResolvedValue({
        catalog: sampleCatalog,
        source: 'cache',
        offlineError: 'Timeout'
      })
    });
    setApiAdapter(mockApi);

    const { getByText } = render(App);

    await waitFor(() => expect(getByText('BepInExPack')).toBeInTheDocument());
    expect(getByText(/cached catalog/i)).toBeInTheDocument();
  });

  it('supports Ctrl+,, Ctrl+1/2, Ctrl+R, /, and Esc keyboard shortcuts', async () => {
    const mockApi = makeApi();
    setApiAdapter(mockApi);
    const loadSpy = vi.spyOn(catalogStore, 'load');

    const { getByRole, getByPlaceholderText, getByText, queryByRole, queryByText } = render(App);

    await waitFor(() => expect(getByText('BepInExPack')).toBeInTheDocument());

    // '/' focuses search when focus is outside inputs
    const searchInput = getByPlaceholderText('Search mods...') as HTMLInputElement;
    const slashEvent = new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true });
    window.dispatchEvent(slashEvent);
    expect(document.activeElement).toBe(searchInput);

    // '/' is ignored when typing inside an <input>
    searchInput.value = '';
    const inInputEvent = new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true });
    const inInputPrevent = vi.spyOn(inInputEvent, 'preventDefault');
    searchInput.dispatchEvent(inInputEvent);
    expect(inInputPrevent).not.toHaveBeenCalled();

    // Open drawer, then Esc closes drawer
    await fireEvent.click(getByRole('button', { name: /Inspect BepInExPack/i }));
    await waitFor(() => expect(getByRole('heading', { name: 'BepInExPack' })).toBeInTheDocument());

    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() =>
      expect(queryByRole('heading', { name: 'BepInExPack' })).not.toBeInTheDocument()
    );

    // Open drawer + dialog -> Esc closes dialog first, then drawer
    await fireEvent.click(getByRole('button', { name: /Inspect BepInExPack/i }));
    await waitFor(() => expect(getByRole('heading', { name: 'BepInExPack' })).toBeInTheDocument());
    modsStore.setPendingDialog({
      kind: 'unmanagedNotice',
      gameId: 'gtfo',
      modId: 'gtfo-bepinex',
      notices: ['Notice 1']
    });
    const dialogEl = await waitFor(() => getByRole('dialog'));
    expect(dialogEl).toBeInTheDocument();

    // Firing Escape on the dialog closes only the dialog, keeping the drawer open
    await fireEvent.keyDown(dialogEl, { key: 'Escape' });
    await waitFor(() => expect(modsStore.pendingDialog).toBeNull());
    expect(workspaceStore.drawerModId).toBe('gtfo-bepinex');

    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(workspaceStore.drawerModId).toBeNull());

    // Ctrl+, switches to Settings
    await fireEvent.keyDown(window, { key: ',', ctrlKey: true });
    await waitFor(() => expect(getByRole('heading', { name: 'Settings' })).toBeInTheDocument());
    expect(queryByText('Appearance')).not.toBeInTheDocument();
    expect(getByText('Game Folders')).toBeInTheDocument();
    expect(getByText('Storage')).toBeInTheDocument();
    expect(getByText('Catalog Source')).toBeInTheDocument();
    expect(getByText('About')).toBeInTheDocument();

    // Ctrl+2 jumps to second game
    await fireEvent.keyDown(window, { key: '2', ctrlKey: true });
    await waitFor(() => expect(getByText('RepoHUD')).toBeInTheDocument());

    // Ctrl+1 jumps to first game
    await fireEvent.keyDown(window, { key: '1', ctrlKey: true });
    await waitFor(() => expect(getByText('BepInExPack')).toBeInTheDocument());

    // Ctrl+R triggers catalogStore.load(true)
    loadSpy.mockClear();
    const refreshEvent = new KeyboardEvent('keydown', {
      key: 'r',
      ctrlKey: true,
      bubbles: true,
      cancelable: true
    });
    window.dispatchEvent(refreshEvent);
    expect(refreshEvent.defaultPrevented).toBe(true);
    await waitFor(() => expect(loadSpy).toHaveBeenCalledWith(true));
  });

  it('displays dismissible modsStore.lastError alert visibly while on SettingsView', async () => {
    const mockApi = makeApi({
      openFolder: vi.fn().mockRejectedValue(new Error('Folder is missing'))
    });
    setApiAdapter(mockApi);

    const { getByRole, queryByRole } = render(App);

    await waitFor(() => expect(getByRole('button', { name: /Settings/i })).toBeInTheDocument());
    await fireEvent.click(getByRole('button', { name: /Settings/i }));
    await waitFor(() => expect(getByRole('heading', { name: 'Settings' })).toBeInTheDocument());

    const openBtn = await waitFor(() => {
      const btn = getByRole('button', { name: /Open GTFO folder/i });
      expect(btn).not.toBeDisabled();
      return btn;
    });
    await fireEvent.click(openBtn);

    const alert = await waitFor(() => getByRole('alert'));
    expect(alert).toHaveTextContent('Folder is missing');

    await fireEvent.click(getByRole('button', { name: /Dismiss error/i }));
    await waitFor(() => expect(queryByRole('alert')).not.toBeInTheDocument());
  });

  it('displays dismissible role=alert banner on Game view when GameHeader folder picker fails', async () => {
    const mockApi = makeApi({
      chooseFolder: vi.fn().mockResolvedValue('C:\\WrongFolder'),
      setGameFolder: vi.fn().mockRejectedValue(
        'RAINSTALLER_ERR:{"code":"ERR_GAME_EXE_MISSING","message":"GTFO.exe not found in selected folder"}'
      )
    });
    setApiAdapter(mockApi);

    const { getByRole, queryByRole } = render(App);

    const pickBtn = await waitFor(() => getByRole('button', { name: /Change game folder/i }));
    await fireEvent.click(pickBtn);

    const alert = await waitFor(() => getByRole('alert'));
    expect(alert).toHaveTextContent('GTFO.exe not found in selected folder');

    await fireEvent.click(getByRole('button', { name: /Dismiss error/i }));
    await waitFor(() => expect(queryByRole('alert')).not.toBeInTheDocument());
    expect(settingsStore.error).toBeNull();
  });
});
