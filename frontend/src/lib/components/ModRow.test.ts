import { describe, it, expect, vi } from 'vitest';
import { render, fireEvent } from '@testing-library/svelte';
import ModRow from './ModRow.svelte';
import type { MergedModItem } from '../types/models';

function makeItem(overrides: Partial<MergedModItem> = {}): MergedModItem {
  return {
    id: 'gtfo-better-hud',
    gameId: 'gtfo',
    name: 'BetterHUD',
    summary: 'Cleaner stamina, ammo, and teammate indicators',
    role: 'plugin',
    tags: ['hud'],
    requires: ['gtfo-bepinex'],
    version: '1.3.0',
    catalogMod: {
      id: 'gtfo-better-hud',
      gameId: 'gtfo',
      name: 'BetterHUD',
      summary: 'Cleaner stamina, ammo, and teammate indicators',
      version: '1.3.0',
      role: 'plugin',
      download: {
        url: 'https://cdn.example.com/gtfo/BetterHUD-1.3.0.dll',
        filename: 'BetterHUD.dll',
        size: 1468006
      },
      install: {
        type: 'file',
        targetDir: 'BepInEx/plugins/BetterHUD'
      },
      unsupportedStrategy: false
    },
    unlisted: false,
    enabled: false,
    hasUpdate: false,
    status: 'not-installed',
    unsupportedStrategy: false,
    busy: false,
    ...overrides
  };
}

function makeHandlers() {
  return {
    onSelect: vi.fn(),
    onInstall: vi.fn(),
    onToggle: vi.fn(),
    onUpdate: vi.fn(),
    onRepair: vi.fn(),
    onCancel: vi.fn()
  };
}

describe('ModRow', () => {
  it('renders Install button for uninstalled mod and triggers onInstall without opening drawer', async () => {
    const handlers = makeHandlers();
    const { getByRole, getByText } = render(ModRow, {
      item: makeItem(),
      selected: false,
      ...handlers
    });

    expect(getByText('BetterHUD')).toBeInTheDocument();
    expect(getByText('1.4 MB')).toBeInTheDocument();

    const installBtn = getByRole('button', { name: /Install BetterHUD/i });
    await fireEvent.click(installBtn);

    expect(handlers.onInstall).toHaveBeenCalledTimes(1);
    expect(handlers.onInstall).toHaveBeenCalledWith('gtfo-better-hud');
    expect(handlers.onSelect).not.toHaveBeenCalled();

    const inspectBtn = getByRole('button', { name: /Inspect BetterHUD/i });
    await fireEvent.click(inspectBtn);
    expect(handlers.onSelect).toHaveBeenCalledTimes(1);
    expect(handlers.onSelect).toHaveBeenCalledWith('gtfo-better-hud');
  });

  it('renders Toggle Switch and Update button when installed with update available', async () => {
    const handlers = makeHandlers();
    const item = makeItem({
      installedVersion: '1.2.0',
      version: '1.3.0',
      enabled: true,
      hasUpdate: true,
      status: 'ok',
      installed: {
        id: 'gtfo-better-hud',
        gameId: 'gtfo',
        name: 'BetterHUD',
        version: '1.2.0',
        enabled: true,
        status: 'ok',
        files: []
      }
    });

    const { getByRole, getByText } = render(ModRow, {
      item,
      selected: true,
      ...handlers
    });

    expect(getByText(/Update 1\.2\.0 → 1\.3\.0/)).toBeInTheDocument();
    expect(getByRole('button', { name: /Inspect BetterHUD/i })).toHaveAttribute(
      'aria-pressed',
      'true'
    );

    const updateBtn = getByRole('button', { name: /Update BetterHUD/i });
    await fireEvent.click(updateBtn);
    expect(handlers.onUpdate).toHaveBeenCalledTimes(1);
    expect(handlers.onUpdate).toHaveBeenCalledWith('gtfo-better-hud');
    expect(handlers.onSelect).not.toHaveBeenCalled();

    const toggle = getByRole('switch', { name: /Toggle BetterHUD/i });
    expect(toggle).toHaveAttribute('aria-checked', 'true');
    await fireEvent.click(toggle);
    expect(handlers.onToggle).toHaveBeenCalledTimes(1);
    expect(handlers.onToggle).toHaveBeenCalledWith('gtfo-better-hud', false);
    expect(handlers.onSelect).not.toHaveBeenCalled();
  });

  it('renders Drifted badge + Repair action and Unlisted badge for removed catalog mods', async () => {
    const handlers = makeHandlers();
    const item = makeItem({
      id: 'gtfo-old-mod',
      name: 'OldCustomMod',
      summary: '',
      catalogMod: undefined,
      unlisted: true,
      enabled: true,
      status: 'drifted',
      installedVersion: '0.9.0',
      version: '0.9.0',
      installed: {
        id: 'gtfo-old-mod',
        gameId: 'gtfo',
        name: 'OldCustomMod',
        version: '0.9.0',
        enabled: true,
        status: 'drifted',
        files: []
      }
    });

    const { getByRole, getByText } = render(ModRow, {
      item,
      selected: false,
      ...handlers
    });

    expect(getByText('Drifted')).toBeInTheDocument();
    expect(getByText('Unlisted')).toBeInTheDocument();

    const repairBtn = getByRole('button', { name: /Repair OldCustomMod/i });
    await fireEvent.click(repairBtn);
    expect(handlers.onRepair).toHaveBeenCalledTimes(1);
    expect(handlers.onRepair).toHaveBeenCalledWith('gtfo-old-mod');
    expect(handlers.onSelect).not.toHaveBeenCalled();
  });

  it('renders "Requires a newer version of Rainstaller" and disables install for unsupportedStrategy', async () => {
    const handlers = makeHandlers();
    const item = makeItem({
      unsupportedStrategy: true
    });

    const { getByRole, getByText } = render(ModRow, {
      item,
      selected: false,
      ...handlers
    });

    expect(getByText('Requires a newer version of Rainstaller')).toBeInTheDocument();
    const installBtn = getByRole('button', { name: /Install BetterHUD/i });
    expect(installBtn).toBeDisabled();
    await fireEvent.click(installBtn);
    expect(handlers.onInstall).not.toHaveBeenCalled();
  });

  it('renders inline progress bar with tabular-nums percentage and Cancel button during download', async () => {
    const handlers = makeHandlers();
    const item = makeItem({
      busy: true,
      opStage: 'downloading',
      progress: {
        modId: 'gtfo-better-hud',
        bytesDownloaded: 939524,
        totalBytes: 1468006,
        percent: 64.2,
        speedBytesPerSec: 2516582,
        etaSeconds: 4
      }
    });

    const { getByRole, getByText } = render(ModRow, {
      item,
      selected: false,
      ...handlers
    });

    const progressbar = getByRole('progressbar', { name: /BetterHUD progress/i });
    expect(progressbar).toHaveAttribute('aria-valuenow', '64');

    const pct = getByText('64%');
    expect(pct).toHaveClass('tabular-nums');
    expect(getByText('2.4 MB/s')).toBeInTheDocument();
    expect(getByText('4s')).toBeInTheDocument();

    const cancelBtn = getByRole('button', { name: /Cancel BetterHUD/i });
    await fireEvent.click(cancelBtn);
    expect(handlers.onCancel).toHaveBeenCalledTimes(1);
    expect(handlers.onCancel).toHaveBeenCalledWith('gtfo-better-hud');
    expect(handlers.onSelect).not.toHaveBeenCalled();
  });

  it('shows stage label and hides Cancel and stale download metrics during post-download stages', () => {
    const handlers = makeHandlers();
    const item = makeItem({
      busy: true,
      opStage: 'deploying',
      progress: {
        modId: 'gtfo-better-hud',
        bytesDownloaded: 1468006,
        totalBytes: 1468006,
        percent: 100,
        speedBytesPerSec: 2516582,
        etaSeconds: 4
      }
    });

    const { getByRole, getByText, queryByRole, queryByText } = render(ModRow, {
      item,
      selected: false,
      ...handlers
    });

    expect(getByText('Deploying…')).toBeInTheDocument();
    expect(queryByRole('button', { name: /Cancel BetterHUD/i })).not.toBeInTheDocument();
    expect(queryByText('100%')).not.toBeInTheDocument();
    expect(queryByText('2.4 MB/s')).not.toBeInTheDocument();
    expect(queryByText('4s')).not.toBeInTheDocument();

    const progressbar = getByRole('progressbar', { name: /BetterHUD progress/i });
    expect(progressbar).not.toHaveAttribute('aria-valuenow');
  });
});
