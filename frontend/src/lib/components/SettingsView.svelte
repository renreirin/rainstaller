<script lang="ts">
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Download from '@lucide/svelte/icons/download';
  import Sun from '@lucide/svelte/icons/sun';
  import Moon from '@lucide/svelte/icons/moon';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';
  import Input from './ui/Input.svelte';
  import { settingsStore } from '../stores/settings.svelte';
  import { catalogStore } from '../stores/catalog.svelte';
  import { updaterStore } from '../stores/updater.svelte';
  import type { DetectResult, Game, ThemeMode } from '../types/models';

  interface Props {
    games: Game[];
    detectResults: Record<string, DetectResult>;
    overrideVerified: Record<string, boolean>;
    onOpenFolder: (path: string) => void;
    onPickGameFolder: (gameId: string) => void;
    onResetGameFolder: (gameId: string) => void;
    onRefreshCatalog: () => void;
    onPickVaultRoot: () => void;
    onClearOrphanCache: () => void;
    onSetTheme: (theme: ThemeMode) => void;
    onCheckUpdate: () => void;
    onApplyUpdate: () => void;
  }

  let {
    games,
    detectResults,
    overrideVerified,
    onOpenFolder,
    onPickGameFolder,
    onResetGameFolder,
    onRefreshCatalog,
    onPickVaultRoot,
    onClearOrphanCache,
    onSetTheme,
    onCheckUpdate,
    onApplyUpdate
  }: Props = $props();

  const themeOptions: Array<{ id: ThemeMode; label: string }> = [
    { id: 'system', label: 'System' },
    { id: 'light', label: 'Light' },
    { id: 'dark', label: 'Dark' }
  ];

  function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
    if (bytes < 1024) return `${Math.round(bytes)} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatTimestamp(iso?: string): string {
    if (!iso) return 'Never';
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString();
  }

  function formatVersion(version: string): string {
    const v = version || '0.1.0';
    return v.startsWith('v') || v.startsWith('V') ? v : `v${v}`;
  }

  const vaultDisplayPath = $derived(
    settingsStore.storageStats?.vaultRoot ||
      settingsStore.settings.vaultRoot ||
      'Default (%APPDATA%\\Rainstaller)'
  );

  const catalogUrl = $derived(
    catalogStore.meta?.url || settingsStore.settings.catalogUrl
  );

  const catalogSourceBadge = $derived.by<{
    label: string;
    tone: 'success' | 'warning' | 'danger';
  }>(() => {
    switch (catalogStore.source) {
      case 'remote':
        return { label: 'Remote', tone: 'success' };
      case 'cache':
        return { label: 'Cached offline', tone: 'warning' };
      default:
        return { label: 'Unavailable', tone: 'danger' };
    }
  });

  const migratePercent = $derived.by(() => {
    const pct = settingsStore.migrateProgress?.percent;
    if (pct === undefined || !Number.isFinite(pct)) return 0;
    return Math.min(100, Math.max(0, pct));
  });

  const updatePercent = $derived.by(() => {
    const pct = updaterStore.progress?.percent;
    if (pct === undefined || !Number.isFinite(pct)) return 0;
    return Math.min(100, Math.max(0, pct));
  });

  const folderRows = $derived(
    games.map((game) => {
      const overridePath = settingsStore.settings.gameFolders[game.id] || '';
      const detected = detectResults[game.id];
      const activePath = overridePath || detected?.path || '';
      const verified = overridePath
        ? Boolean(overrideVerified[game.id])
        : Boolean(detected?.verified);
      return {
        game,
        overridePath,
        activePath,
        verified
      };
    })
  );
</script>

<div class="rs-settings">
  <header class="rs-settings-header">
    <h1 class="rs-settings-title text-page-title">Settings</h1>
  </header>

  <div class="rs-settings-scroll scroll-stable">
    <div class="rs-settings-inner">
      {#if settingsStore.error}
        <div class="rs-settings-alert" role="alert">
          {settingsStore.error.message}
        </div>
      {/if}

      <!-- 1. Appearance -->
      <section class="rs-settings-section">
        <div class="rs-section-header">
          <h2 class="rs-section-heading">Appearance</h2>
          <p class="rs-section-desc text-body-secondary">
            Choose Snowberry White light mode, dark mode, or follow Windows.
          </p>
        </div>

        <div class="rs-theme-group" role="group" aria-label="Theme mode">
          {#each themeOptions as option (option.id)}
            <button
              type="button"
              class="rs-theme-btn {settingsStore.settings.theme === option.id
                ? 'rs-theme-btn--active'
                : ''}"
              aria-pressed={settingsStore.settings.theme === option.id}
              onclick={() => onSetTheme(option.id)}
            >
              {#if option.id === 'system'}
                <Monitor size={14} strokeWidth={1.75} aria-hidden="true" />
              {:else if option.id === 'light'}
                <Sun size={14} strokeWidth={1.75} aria-hidden="true" />
              {:else}
                <Moon size={14} strokeWidth={1.75} aria-hidden="true" />
              {/if}
              <span>{option.label}</span>
            </button>
          {/each}
        </div>
      </section>

      <!-- 2. Game Folders -->
      <section class="rs-settings-section">
        <div class="rs-section-header">
          <h2 class="rs-section-heading">Game Folders</h2>
          <p class="rs-section-desc text-body-secondary">
            Detected Steam libraries and manual path overrides.
          </p>
        </div>

        {#if games.length === 0}
          <p class="rs-empty-note text-body-secondary">No games loaded from catalog.</p>
        {:else}
          <ul class="rs-folder-list">
            {#each folderRows as row (row.game.id)}
              <li class="rs-folder-item">
                <div class="rs-folder-top">
                  <div class="rs-folder-title-row">
                    <span
                      class="rs-status-dot {row.activePath && row.verified
                        ? 'rs-status-dot--ok'
                        : 'rs-status-dot--warn'}"
                      aria-hidden="true"
                    ></span>
                    <span class="rs-folder-name text-row-title">{row.game.name}</span>
                    {#if row.activePath && row.verified}
                      <Badge tone="success">Verified</Badge>
                    {:else if row.activePath}
                      <Badge tone="warning">Unverified</Badge>
                    {:else}
                      <Badge tone="warning">Not found</Badge>
                    {/if}
                    {#if row.overridePath}
                      <Badge tone="neutral">Override</Badge>
                    {/if}
                  </div>

                  <div class="rs-folder-actions">
                    <Button
                      variant="secondary"
                      size="sm"
                      onclick={() => onPickGameFolder(row.game.id)}
                    >
                      <FolderOpen size={13} strokeWidth={1.75} aria-hidden="true" />
                      <span>Browse</span>
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={!row.activePath}
                      aria-label="Open {row.game.name} folder"
                      onclick={() => onOpenFolder(row.activePath)}
                    >
                      <ExternalLink size={13} strokeWidth={1.75} aria-hidden="true" />
                      <span>Open</span>
                    </Button>
                    {#if row.overridePath}
                      <Button
                        variant="ghost"
                        size="sm"
                        aria-label="Reset {row.game.name} folder"
                        onclick={() => onResetGameFolder(row.game.id)}
                      >
                        <RotateCcw size={13} strokeWidth={1.75} aria-hidden="true" />
                        <span>Reset</span>
                      </Button>
                    {/if}
                  </div>
                </div>

                <div class="rs-folder-path text-meta-mono selectable">
                  {row.activePath || 'Not detected'}
                </div>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <!-- 3. Storage -->
      <section class="rs-settings-section">
        <div class="rs-section-header">
          <h2 class="rs-section-heading">Storage</h2>
          <p class="rs-section-desc text-body-secondary">
            Local mod vault, original file backups, and orphan cache cleanup.
          </p>
        </div>

        <div class="rs-storage-root-row">
          <div class="rs-path-box text-meta-mono selectable">{vaultDisplayPath}</div>
          <Button
            variant="secondary"
            size="sm"
            disabled={settingsStore.migrating}
            onclick={onPickVaultRoot}
          >
            Change
          </Button>
        </div>

        {#if settingsStore.migrating || settingsStore.migrateProgress}
          <div class="rs-progress-card">
            <div class="rs-progress-meta text-meta-mono">
              <span>{settingsStore.migrateProgress?.stage || 'Migrating storage…'}</span>
              <span class="tabular-nums">
                {Math.round(migratePercent)}%
                {#if settingsStore.migrateProgress}
                  · {settingsStore.migrateProgress.filesCopied}/{settingsStore.migrateProgress.totalFiles} files
                {/if}
              </span>
            </div>
            <div
              class="rs-progress-track"
              role="progressbar"
              aria-label="Storage migration progress"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={Math.round(migratePercent)}
            >
              <div class="rs-progress-fill" style="width: {migratePercent}%"></div>
            </div>
          </div>
        {/if}

        <div class="rs-stats-grid">
          <div class="rs-stat-card">
            <span class="rs-stat-label text-section-label">Vault</span>
            <span class="rs-stat-value text-meta-mono tabular-nums">
              {settingsStore.storageStats
                ? formatBytes(settingsStore.storageStats.vaultBytes)
                : '—'}
            </span>
          </div>
          <div class="rs-stat-card">
            <span class="rs-stat-label text-section-label">Backups</span>
            <span class="rs-stat-value text-meta-mono tabular-nums">
              {settingsStore.storageStats
                ? formatBytes(settingsStore.storageStats.backupBytes)
                : '—'}
            </span>
          </div>
          <div class="rs-stat-card">
            <span class="rs-stat-label text-section-label">Orphans</span>
            <span class="rs-stat-value text-meta-mono tabular-nums">
              {settingsStore.storageStats
                ? formatBytes(settingsStore.storageStats.orphanBytes)
                : '—'}
            </span>
          </div>
        </div>

        <div>
          <Button
            variant="secondary"
            size="sm"
            disabled={settingsStore.migrating ||
              (settingsStore.storageStats !== null &&
                settingsStore.storageStats.orphanBytes === 0)}
            onclick={onClearOrphanCache}
          >
            <Trash2 size={13} strokeWidth={1.75} aria-hidden="true" />
            <span>Clear Orphan Cache</span>
          </Button>
        </div>
      </section>

      <!-- 4. Catalog Source -->
      <section class="rs-settings-section">
        <div class="rs-section-header">
          <h2 class="rs-section-heading">Catalog Source</h2>
          <p class="rs-section-desc text-body-secondary">
            Remote HTTPS mod catalog with automatic local caching.
          </p>
        </div>

        <div class="rs-storage-root-row">
          <Input
            value={catalogUrl}
            readonly
            aria-label="Catalog URL"
            class="text-meta-mono selectable"
          />
          <Button
            variant="secondary"
            size="sm"
            disabled={catalogStore.loading}
            onclick={onRefreshCatalog}
          >
            <RefreshCw
              size={13}
              strokeWidth={1.75}
              class={catalogStore.loading ? 'rs-spin' : ''}
              aria-hidden="true"
            />
            <span>Refresh</span>
          </Button>
        </div>

        <div class="rs-catalog-meta text-body-secondary">
          <Badge tone={catalogSourceBadge.tone}>{catalogSourceBadge.label}</Badge>
          {#if catalogStore.meta}
            <span class="tabular-nums">
              {catalogStore.meta.gameCount} games · {catalogStore.meta.modCount} mods
            </span>
            <span class="rs-meta-sep" aria-hidden="true">·</span>
            <span>Fetched {formatTimestamp(catalogStore.meta.fetchedAt)}</span>
          {/if}
        </div>

        {#if catalogStore.schemaError}
          <p class="rs-inline-warn">{catalogStore.schemaError}</p>
        {:else if catalogStore.offlineError}
          <p class="rs-inline-warn">{catalogStore.offlineError}</p>
        {/if}
      </section>

      <!-- 5. About -->
      <section class="rs-settings-section">
        <div class="rs-section-header">
          <h2 class="rs-section-heading">About</h2>
          <p class="rs-section-desc text-body-secondary">
            Rainstaller {formatVersion(updaterStore.currentVersion)}
          </p>
        </div>

        <div class="rs-about-row">
          <Button
            variant="secondary"
            size="sm"
            disabled={updaterStore.checking || updaterStore.applying}
            onclick={onCheckUpdate}
          >
            <RefreshCw
              size={13}
              strokeWidth={1.75}
              class={updaterStore.checking ? 'rs-spin' : ''}
              aria-hidden="true"
            />
            <span>{updaterStore.checking ? 'Checking…' : 'Check for Updates'}</span>
          </Button>

          {#if updaterStore.info && !updaterStore.info.hasUpdate}
            <span class="rs-up-to-date text-body-secondary">You're up to date.</span>
          {/if}
        </div>

        {#if updaterStore.error}
          <p class="rs-inline-warn">{updaterStore.error.message}</p>
        {/if}

        {#if updaterStore.info?.hasUpdate}
          <div class="rs-update-card">
            <div class="rs-update-top">
              <Badge tone="warning">
                Update available: {formatVersion(updaterStore.info.latestVersion)}
              </Badge>
              <Button
                variant="primary"
                size="sm"
                disabled={updaterStore.applying}
                onclick={onApplyUpdate}
              >
                <Download size={13} strokeWidth={1.75} aria-hidden="true" />
                <span>{updaterStore.applying ? 'Updating…' : 'Apply Update'}</span>
              </Button>
            </div>

            {#if updaterStore.info.notes}
              <p class="rs-update-notes text-body-secondary selectable">
                {updaterStore.info.notes}
              </p>
            {/if}

            {#if updaterStore.applying || updaterStore.progress}
              <div class="rs-progress-card">
                <div class="rs-progress-meta text-meta-mono">
                  <span>Downloading update…</span>
                  <span class="tabular-nums">{Math.round(updatePercent)}%</span>
                </div>
                <div
                  class="rs-progress-track"
                  role="progressbar"
                  aria-label="App update progress"
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(updatePercent)}
                >
                  <div class="rs-progress-fill" style="width: {updatePercent}%"></div>
                </div>
              </div>
            {/if}
          </div>
        {/if}
      </section>
    </div>
  </div>
</div>

<style>
  .rs-settings {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  .rs-settings-header {
    display: flex;
    align-items: center;
    height: 64px;
    flex-shrink: 0;
    padding: 0 24px;
    background-color: var(--bg-canvas);
    border-bottom: 1px solid var(--border);
  }

  .rs-settings-title {
    margin: 0;
    color: var(--text-primary);
  }

  .rs-settings-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .rs-settings-inner {
    max-width: 720px;
    padding: 0 24px 32px;
  }

  .rs-settings-alert {
    margin-top: 16px;
    padding: 10px 12px;
    border: 1px solid color-mix(in srgb, var(--danger) 28%, transparent);
    border-radius: 8px;
    background-color: var(--danger-soft);
    color: var(--danger);
    font-size: 13px;
  }

  .rs-settings-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 20px 0;
    border-bottom: 1px solid var(--border);
  }

  .rs-settings-section:last-child {
    border-bottom: 0;
  }

  .rs-section-header {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .rs-section-heading {
    margin: 0;
    font-size: 15px;
    line-height: 22px;
    font-weight: 600;
    letter-spacing: -0.01em;
    color: var(--text-primary);
  }

  .rs-section-desc {
    margin: 0;
    color: var(--text-secondary);
  }

  .rs-theme-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    width: fit-content;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-subtle);
  }

  .rs-theme-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-secondary);
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  .rs-theme-btn:hover:not(.rs-theme-btn--active) {
    color: var(--text-primary);
  }

  .rs-theme-btn--active {
    background-color: var(--brand-soft);
    color: var(--brand);
  }

  .rs-empty-note {
    margin: 0;
    color: var(--text-muted);
  }

  .rs-folder-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rs-folder-item {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-subtle);
  }

  .rs-folder-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .rs-folder-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .rs-status-dot {
    width: 7px;
    height: 7px;
    flex-shrink: 0;
    border-radius: 9999px;
  }

  .rs-status-dot--ok {
    background-color: var(--success);
  }

  .rs-status-dot--warn {
    background-color: var(--warning);
  }

  .rs-folder-name {
    color: var(--text-primary);
  }

  .rs-folder-actions {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .rs-folder-path {
    color: var(--text-secondary);
    overflow-wrap: anywhere;
  }

  .rs-storage-root-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .rs-path-box {
    flex: 1;
    min-width: 0;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background-color: var(--bg-subtle);
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .rs-stats-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }

  .rs-stat-card {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-subtle);
  }

  .rs-stat-label {
    color: var(--text-muted);
  }

  .rs-stat-value {
    color: var(--text-primary);
    font-weight: 500;
  }

  .rs-progress-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-subtle);
  }

  .rs-progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    color: var(--text-secondary);
  }

  .rs-progress-track {
    width: 100%;
    height: 4px;
    border-radius: 9999px;
    background-color: var(--brand-soft);
    overflow: hidden;
  }

  .rs-progress-fill {
    height: 100%;
    background-color: var(--brand);
    transition: width 120ms ease-out;
  }

  .rs-catalog-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    color: var(--text-muted);
  }

  .rs-meta-sep {
    opacity: 0.6;
  }

  .rs-inline-warn {
    margin: 0;
    font-size: 12px;
    color: var(--warning);
  }

  .rs-about-row {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .rs-up-to-date {
    color: var(--success);
  }

  .rs-update-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-subtle);
  }

  .rs-update-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .rs-update-notes {
    margin: 0;
    white-space: pre-wrap;
    color: var(--text-secondary);
  }

  .rs-settings :global(.rs-spin) {
    animation: rs-settings-spin 0.8s linear infinite;
  }

  @keyframes rs-settings-spin {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }
</style>
