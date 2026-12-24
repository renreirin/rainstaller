import { describe, it, expect, vi } from 'vitest';
import { render, fireEvent } from '@testing-library/svelte';
import ModDrawer from './ModDrawer.svelte';
import type { MergedModItem, VerifyResult } from '../types/models';

function makeMod(overrides: Partial<MergedModItem> = {}): MergedModItem {
  return {
    id: 'gtfo-better-hud',
    gameId: 'gtfo',
    name: 'BetterHUD',
    summary: 'Cleaner stamina and ammo indicators',
    description: 'Full description for BetterHUD with custom layout options.',
    author: 'Ren',
    role: 'plugin',
    tags: ['hud', 'qol'],
    requires: ['gtfo-bepinex', 'gtfo-api', 'gtfo-optional-lib'],
    version: '1.3.0',
    installedVersion: '1.2.0',
    installed: {
      id: 'gtfo-better-hud',
      gameId: 'gtfo',
      name: 'BetterHUD',
      version: '1.2.0',
      enabled: true,
      status: 'ok',
      requires: ['gtfo-bepinex', 'gtfo-api', 'gtfo-optional-lib'],
      files: [
        {
          relPath: 'BepInEx/plugins/BetterHUD/BetterHUD.dll',
          sha256: 'abc123',
          size: 20480,
          backedUp: true,
          preserve: false
        },
        {
          relPath: 'BepInEx/config/BetterHUD.cfg',
          sha256: 'def456',
          size: 1024,
          backedUp: false,
          preserve: true,
          preservedOnDisable: true
        }
      ]
    },
    unlisted: false,
    enabled: true,
    hasUpdate: true,
    status: 'ok',
    unsupportedStrategy: false,
    busy: false,
    ...overrides
  };
}

function makeAllMods(target: MergedModItem): MergedModItem[] {
  return [
    target,
    {
      id: 'gtfo-bepinex',
      gameId: 'gtfo',
      name: 'BepInExPack',
      summary: 'Core framework',
      role: 'framework',
      tags: [],
      requires: [],
      version: '3.2.2',
      installedVersion: '3.2.2',
      installed: {
        id: 'gtfo-bepinex',
        gameId: 'gtfo',
        name: 'BepInExPack',
        version: '3.2.2',
        enabled: true,
        status: 'ok',
        files: []
      },
      unlisted: false,
      enabled: true,
      hasUpdate: false,
      status: 'ok',
      unsupportedStrategy: false,
      busy: false
    },
    {
      id: 'gtfo-api',
      gameId: 'gtfo',
      name: 'GTFO-API',
      summary: 'Modding API',
      role: 'library',
      tags: [],
      requires: [],
      version: '0.4.1',
      installedVersion: '0.4.1',
      installed: {
        id: 'gtfo-api',
        gameId: 'gtfo',
        name: 'GTFO-API',
        version: '0.4.1',
        enabled: false,
        status: 'ok',
        files: []
      },
      unlisted: false,
      enabled: false,
      hasUpdate: false,
      status: 'ok',
      unsupportedStrategy: false,
      busy: false
    },
    {
      id: 'gtfo-optional-lib',
      gameId: 'gtfo',
      name: 'OptionalLib',
      summary: 'Helper library',
      tags: [],
      requires: [],
      version: '1.0.0',
      unlisted: false,
      enabled: false,
      hasUpdate: false,
      status: 'not-installed',
      unsupportedStrategy: false,
      busy: false
    }
  ];
}

function makeHandlers() {
  return {
    onClose: vi.fn(),
    onSelectMod: vi.fn(),
    onInstall: vi.fn(),
    onToggle: vi.fn(),
    onUpdate: vi.fn(),
    onRepair: vi.fn(),
    onCancel: vi.fn(),
    onVerify: vi.fn(),
    onUninstall: vi.fn()
  };
}

describe('ModDrawer', () => {
  it('renders metadata, clickable dependencies with live status dots, collapsible deployed files, and Danger Zone', async () => {
    const item = makeMod();
    const handlers = makeHandlers();
    const verifyResult: VerifyResult = {
      ok: false,
      missing: ['BepInEx/plugins/BetterHUD/missing.dll'],
      corrupted: [],
      vaultMissing: false,
      modifiedConfigs: ['BepInEx/config/BetterHUD.cfg']
    };

    const { getByText, getByRole, queryByText } = render(ModDrawer, {
      item,
      allMods: makeAllMods(item),
      verifyResult,
      ...handlers
    });

    // Metadata & About
    expect(getByRole('heading', { name: 'BetterHUD' })).toBeInTheDocument();
    expect(getByText(/Ren/)).toBeInTheDocument();
    expect(getByText('Full description for BetterHUD with custom layout options.')).toHaveClass(
      'selectable'
    );
    expect(getByText('hud')).toBeInTheDocument();
    expect(getByText('qol')).toBeInTheDocument();

    // Dependencies with live statuses
    const bepBtn = getByRole('button', { name: /BepInExPack/i });
    expect(bepBtn).toHaveTextContent('Enabled');
    const apiBtn = getByRole('button', { name: /GTFO-API/i });
    expect(apiBtn).toHaveTextContent('Disabled');
    const optBtn = getByRole('button', { name: /OptionalLib/i });
    expect(optBtn).toHaveTextContent('Not Installed');

    await fireEvent.click(apiBtn);
    expect(handlers.onSelectMod).toHaveBeenCalledWith('gtfo-api');

    // Deployed files collapsed by default, then expandable
    expect(queryByText('BepInEx/plugins/BetterHUD/BetterHUD.dll')).not.toBeInTheDocument();
    const filesToggle = getByRole('button', { name: /Deployed Files/i });
    expect(filesToggle).toHaveAttribute('aria-expanded', 'false');
    await fireEvent.click(filesToggle);
    expect(filesToggle).toHaveAttribute('aria-expanded', 'true');

    const dllPath = getByText('BepInEx/plugins/BetterHUD/BetterHUD.dll');
    expect(dllPath).toHaveClass('selectable');
    expect(getByText('Backup')).toBeInTheDocument();
    expect(getByText('Preserved')).toBeInTheDocument();

    // Danger Zone + inline VerifyResult
    expect(getByText('BepInEx/plugins/BetterHUD/missing.dll')).toBeInTheDocument();
    await fireEvent.click(getByRole('button', { name: /Verify Integrity/i }));
    expect(handlers.onVerify).toHaveBeenCalledWith('gtfo-better-hud');

    await fireEvent.click(getByRole('button', { name: /Repair from Vault/i }));
    expect(handlers.onRepair).toHaveBeenCalledWith('gtfo-better-hud');

    await fireEvent.click(getByRole('button', { name: /Uninstall/i }));
    expect(handlers.onUninstall).toHaveBeenCalledWith('gtfo-better-hud');
  });

  it('hides Danger Zone for uninstalled mods and calls onInstall', async () => {
    const item = makeMod({
      installed: undefined,
      installedVersion: undefined,
      enabled: false,
      hasUpdate: false,
      status: 'not-installed'
    });
    const handlers = makeHandlers();

    const { queryByText, getByRole } = render(ModDrawer, {
      item,
      allMods: [item],
      ...handlers
    });

    expect(queryByText('Danger Zone')).not.toBeInTheDocument();
    await fireEvent.click(getByRole('button', { name: /^Install$/i }));
    expect(handlers.onInstall).toHaveBeenCalledWith('gtfo-better-hud');
  });

  it('dismisses drawer on Close button and backdrop click', async () => {
    const item = makeMod();
    const handlers = makeHandlers();

    const { getByRole, getByTestId } = render(ModDrawer, {
      item,
      allMods: makeAllMods(item),
      ...handlers
    });

    await fireEvent.click(getByRole('button', { name: /Close drawer/i }));
    expect(handlers.onClose).toHaveBeenCalledTimes(1);

    await fireEvent.click(getByTestId('mod-drawer-backdrop'));
    expect(handlers.onClose).toHaveBeenCalledTimes(2);
  });
});
