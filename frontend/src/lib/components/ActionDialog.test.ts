import { describe, it, expect, vi } from 'vitest';
import { render, fireEvent, waitFor } from '@testing-library/svelte';
import ActionDialog from './ActionDialog.svelte';
import type { MergedModItem, PendingDialog } from '../types/models';

const mockMods: MergedModItem[] = [
  {
    id: 'bepinex',
    gameId: 'gtfo',
    name: 'BepInExPack',
    summary: '',
    tags: [],
    requires: [],
    version: '3.2.2',
    unlisted: false,
    enabled: true,
    hasUpdate: false,
    status: 'ok',
    unsupportedStrategy: false,
    busy: false
  },
  {
    id: 'better-hud',
    gameId: 'gtfo',
    name: 'BetterHUD',
    summary: '',
    tags: [],
    requires: ['bepinex'],
    version: '1.3.0',
    unlisted: false,
    enabled: true,
    hasUpdate: false,
    status: 'ok',
    unsupportedStrategy: false,
    busy: false
  },
  {
    id: 'ping-plus',
    gameId: 'gtfo',
    name: 'PingPlus',
    summary: '',
    tags: [],
    requires: ['bepinex'],
    version: '1.0.0',
    unlisted: false,
    enabled: true,
    hasUpdate: false,
    status: 'ok',
    unsupportedStrategy: false,
    busy: false
  }
];

function makeHandlers() {
  return {
    onDismiss: vi.fn(),
    onConfirmCascadeDisable: vi.fn(),
    onConfirmCascadeUninstall: vi.fn(),
    onConfirmEnableWithDeps: vi.fn(),
    onConfirmUninstall: vi.fn(),
    onConfirmFolderSwitch: vi.fn()
  };
}

describe('ActionDialog', () => {
  it('renders dependentDisable with exact dependent names and invokes cascade confirm', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'dependentDisable',
      gameId: 'gtfo',
      modId: 'bepinex',
      modName: 'BepInExPack',
      dependents: ['better-hud', 'ping-plus'],
      message: 'Required by 2 active mods.'
    };

    const { getByRole, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('BetterHUD')).toBeInTheDocument();
    expect(getByText('PingPlus')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: /Disable all 3/i }));
    expect(handlers.onConfirmCascadeDisable).toHaveBeenCalledWith('gtfo', 'bepinex');
  });

  it('renders dependentUninstall and passes removeModifiedConfigs on cascade confirm', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'dependentUninstall',
      gameId: 'gtfo',
      modId: 'bepinex',
      modName: 'BepInExPack',
      dependents: ['better-hud'],
      removeModifiedConfigs: true,
      message: 'Required by 1 active mod.'
    };

    const { getByRole, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('BetterHUD')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: /Uninstall all 2/i }));
    expect(handlers.onConfirmCascadeUninstall).toHaveBeenCalledWith('gtfo', 'bepinex', true);
  });

  it('renders conflict with exact colliding file path and owning mod name', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'conflict',
      gameId: 'gtfo',
      modId: 'ping-plus',
      conflictModId: 'better-hud',
      path: 'BepInEx/plugins/shared.dll',
      message: 'File already managed by another enabled mod.'
    };

    const { getByRole, getByText, getAllByRole } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('BepInEx/plugins/shared.dll')).toBeInTheDocument();
    expect(getByText('BetterHUD')).toBeInTheDocument();

    const closeButtons = getAllByRole('button', { name: 'Close' });
    await fireEvent.click(closeButtons[closeButtons.length - 1]);
    expect(handlers.onDismiss).toHaveBeenCalledTimes(1);
  });

  it('renders missingDepsEnable and confirms enable when all deps are installed', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'missingDepsEnable',
      gameId: 'gtfo',
      modId: 'better-hud',
      modName: 'BetterHUD',
      missingDeps: ['bepinex'],
      disabledDeps: ['bepinex'],
      notInstalledDeps: [],
      message: 'Dependencies are currently disabled.'
    };

    const { getByRole, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('BepInExPack')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: /Enable all/i }));
    expect(handlers.onConfirmEnableWithDeps).toHaveBeenCalledWith('gtfo', 'better-hud');
  });

  it('defaults removeModifiedConfigs unchecked on uninstallConfirm and passes boolean on confirm', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'uninstallConfirm',
      gameId: 'gtfo',
      modId: 'better-hud',
      modName: 'BetterHUD',
      modifiedConfigs: ['BepInEx/config/BetterHUD.cfg'],
      hasModifiedConfigs: true,
      removeModifiedConfigs: false
    };

    const { getByRole, getByLabelText, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('BepInEx/config/BetterHUD.cfg')).toBeInTheDocument();

    const checkbox = getByLabelText(/Also delete modified config files/i) as HTMLInputElement;
    expect(checkbox.checked).toBe(false);

    // Check and confirm -> true
    await fireEvent.click(checkbox);
    expect(checkbox.checked).toBe(true);
    await fireEvent.click(getByRole('button', { name: /^Uninstall$/i }));
    expect(handlers.onConfirmUninstall).toHaveBeenCalledWith('gtfo', 'better-hud', true);
  });

  it('passes false on uninstallConfirm when checkbox remains unchecked', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'uninstallConfirm',
      gameId: 'gtfo',
      modId: 'better-hud',
      modName: 'BetterHUD',
      modifiedConfigs: ['BepInEx/config/BetterHUD.cfg'],
      hasModifiedConfigs: true,
      removeModifiedConfigs: false
    };

    const { getByRole, getByLabelText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    const checkbox = getByLabelText(/Also delete modified config files/i) as HTMLInputElement;
    expect(checkbox.checked).toBe(false);
    await fireEvent.click(getByRole('button', { name: /^Uninstall$/i }));
    expect(handlers.onConfirmUninstall).toHaveBeenCalledWith('gtfo', 'better-hud', false);
  });

  it('renders folderSwitch warning and invokes disable mods & switch folder', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'folderSwitch',
      gameId: 'gtfo',
      targetPath: 'D:\\SteamLibrary\\steamapps\\common\\GTFO',
      deployedRoot: 'C:\\Steam\\steamapps\\common\\GTFO',
      message: 'Active mods are deployed in the current folder.'
    };

    const { getByRole, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('D:\\SteamLibrary\\steamapps\\common\\GTFO')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: /Disable mods & switch folder/i }));
    expect(handlers.onConfirmFolderSwitch).toHaveBeenCalledWith(
      'gtfo',
      'D:\\SteamLibrary\\steamapps\\common\\GTFO'
    );
  });

  it('renders unmanagedNotice and dismisses cleanly', async () => {
    const handlers = makeHandlers();
    const dialog: PendingDialog = {
      kind: 'unmanagedNotice',
      gameId: 'gtfo',
      modId: 'better-hud',
      notices: ['Backed up existing file: winhttp.dll']
    };

    const { getByRole, getByText } = render(ActionDialog, {
      dialog,
      allMods: mockMods,
      ...handlers
    });

    await waitFor(() => expect(getByRole('dialog')).toBeInTheDocument());
    expect(getByText('Backed up existing file: winhttp.dll')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: /Got it/i }));
    expect(handlers.onDismiss).toHaveBeenCalledTimes(1);
  });
});
