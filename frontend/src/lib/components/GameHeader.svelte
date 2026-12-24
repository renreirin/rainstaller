<script lang="ts">
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Pencil from '@lucide/svelte/icons/pencil';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import ArrowDownToLine from '@lucide/svelte/icons/arrow-down-to-line';
  import Button from './ui/Button.svelte';
  import Tooltip from './ui/Tooltip.svelte';

  interface Props {
    gameName: string;
    folderPath: string;
    folderVerified: boolean;
    updateCount: number;
    refreshing?: boolean;
    updatingAll?: boolean;
    onOpenFolder: () => void;
    onPickFolder: () => void;
    onRefresh: () => void;
    onUpdateAll: () => void;
  }

  let {
    gameName,
    folderPath,
    folderVerified,
    updateCount,
    refreshing = false,
    updatingAll = false,
    onOpenFolder,
    onPickFolder,
    onRefresh,
    onUpdateAll
  }: Props = $props();

  function compactPath(raw: string): string {
    if (raw.length <= 36) return raw;
    const sep = raw.includes('\\') ? '\\' : '/';
    const isUnc = raw.startsWith('\\\\');
    const parts = raw.split(/[\\/]+/).filter(Boolean);
    if (parts.length <= 3) return raw;
    const root = isUnc ? `\\\\${parts[0]}\\${parts[1]}` : parts[0];
    const tail = parts.slice(-2).join(sep);
    return `${root}${sep}…${sep}${tail}`;
  }

  const hasFolder = $derived(folderPath.trim().length > 0);
  const chipWarning = $derived(!hasFolder || !folderVerified);
  const displayPath = $derived(hasFolder ? compactPath(folderPath) : 'Select game folder');
  const pickLabel = $derived(hasFolder ? 'Change game folder' : 'Choose game folder');
</script>

<header class="rs-game-header">
  <div class="rs-header-left">
    <h1 class="rs-game-title text-page-title">{gameName}</h1>

    <div
      class="rs-folder-chip {chipWarning ? 'rs-folder-chip--warning' : ''}"
      data-verified={hasFolder && folderVerified ? 'true' : 'false'}
    >
      <button
        type="button"
        class="rs-folder-main"
        title={hasFolder ? folderPath : 'Choose the game installation folder'}
        aria-label={hasFolder ? `Open game folder: ${folderPath}` : 'Select game folder'}
        onclick={hasFolder ? onOpenFolder : onPickFolder}
      >
        <span
          class="rs-folder-dot {hasFolder && folderVerified ? 'rs-folder-dot--ok' : 'rs-folder-dot--warn'}"
          aria-hidden="true"
        ></span>
        <span class="rs-folder-path text-meta-mono">{displayPath}</span>
        {#if hasFolder}
          <ExternalLink size={12} strokeWidth={1.75} class="rs-folder-ext" aria-hidden="true" />
        {/if}
      </button>

      <span class="rs-folder-divider" aria-hidden="true"></span>

      <Tooltip text={pickLabel} side="bottom">
        <button
          type="button"
          class="rs-folder-pick"
          aria-label={pickLabel}
          onclick={onPickFolder}
        >
          {#if hasFolder}
            <Pencil size={12} strokeWidth={1.75} aria-hidden="true" />
          {:else}
            <FolderOpen size={13} strokeWidth={1.75} aria-hidden="true" />
          {/if}
        </button>
      </Tooltip>
    </div>
  </div>

  <div class="rs-header-right">
    <Tooltip text="Refresh catalog (Ctrl+R)" side="bottom">
      <Button
        variant="ghost"
        size="sm"
        class="rs-header-icon-btn"
        aria-label="Refresh catalog"
        disabled={refreshing}
        onclick={onRefresh}
      >
        <RefreshCw
          size={15}
          strokeWidth={1.75}
          class={refreshing ? 'rs-spin' : ''}
          aria-hidden="true"
        />
      </Button>
    </Tooltip>

    {#if updateCount > 0}
      <Button
        variant="primary"
        size="sm"
        disabled={updatingAll}
        onclick={onUpdateAll}
      >
        <ArrowDownToLine size={14} strokeWidth={1.75} aria-hidden="true" />
        <span class="tabular-nums">Update All ({updateCount})</span>
      </Button>
    {/if}
  </div>
</header>

<style>
  .rs-game-header {
    position: relative;
    z-index: 10;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 68px;
    flex-shrink: 0;
    padding: 12px 20px;
    border: 1px solid var(--glass-rim);
    border-radius: 18px;
    background-color: var(--bg-glass);
    backdrop-filter: blur(var(--glass-blur)) saturate(135%);
    -webkit-backdrop-filter: blur(var(--glass-blur)) saturate(135%);
    box-shadow: var(--shadow-glass-modal);
  }

  .rs-header-left {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
    flex: 1;
  }

  .rs-game-title {
    margin: 0;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    flex-shrink: 1;
  }

  .rs-folder-chip {
    display: inline-flex;
    align-items: center;
    min-width: 0;
    max-width: 340px;
    height: 32px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background-color: var(--bg-glass-control);
    box-shadow: var(--shadow-glass-sm);
    overflow: hidden;
    transition: border-color 180ms var(--ease-fluid);
  }

  .rs-folder-chip:hover {
    border-color: var(--border-strong);
  }

  .rs-folder-chip--warning {
    border-color: color-mix(in srgb, var(--warning) 32%, transparent);
    background-color: var(--warning-soft);
    box-shadow: none;
  }

  .rs-folder-main {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 100%;
    min-width: 0;
    padding: 0 8px 0 9px;
    border: 0;
    background: transparent;
    color: var(--text-secondary);
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  .rs-folder-main:hover {
    background-color: color-mix(in srgb, var(--text-primary) 5%, transparent);
    color: var(--text-primary);
  }

  .rs-folder-chip--warning .rs-folder-main {
    color: var(--warning);
  }

  .rs-folder-dot {
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: 9999px;
  }

  .rs-folder-dot--ok {
    background-color: var(--success);
  }

  .rs-folder-dot--warn {
    background-color: var(--warning);
  }

  .rs-folder-path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-folder-main :global(.rs-folder-ext) {
    flex-shrink: 0;
    color: var(--text-muted);
  }

  .rs-folder-divider {
    width: 1px;
    height: 16px;
    flex-shrink: 0;
    background-color: var(--border);
  }

  .rs-folder-chip--warning .rs-folder-divider {
    background-color: color-mix(in srgb, var(--warning) 24%, transparent);
  }

  .rs-folder-chip :global(.rs-tooltip-trigger) {
    height: 100%;
    flex-shrink: 0;
  }

  .rs-folder-pick {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 100%;
    flex-shrink: 0;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  .rs-folder-pick:hover {
    background-color: color-mix(in srgb, var(--text-primary) 5%, transparent);
    color: var(--text-primary);
  }

  .rs-header-right {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
  }

  .rs-header-right :global(.rs-header-icon-btn) {
    width: 32px;
    height: 32px;
    padding: 0;
  }

  .rs-header-right :global(.rs-spin) {
    animation: rs-spin 0.8s linear infinite;
  }

  @keyframes rs-spin {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }
</style>
