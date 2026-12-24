<script lang="ts">
  import { slide } from 'svelte/transition';
  import { quintOut } from 'svelte/easing';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';
  import Switch from './ui/Switch.svelte';
  import type { MergedModItem } from '../types/models';

  interface Props {
    item: MergedModItem;
    selected: boolean;
    onSelect: (modId: string) => void;
    onInstall: (modId: string) => void;
    onToggle: (modId: string, enabled: boolean) => void;
    onUpdate: (modId: string) => void;
    onRepair: (modId: string) => void;
    onCancel: (modId: string) => void;
  }

  let {
    item,
    selected,
    onSelect,
    onInstall,
    onToggle,
    onUpdate,
    onRepair,
    onCancel
  }: Props = $props();

  function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
    if (bytes < 1024) return `${Math.round(bytes)} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatSpeed(bytesPerSec: number): string {
    if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return '';
    return `${formatBytes(bytesPerSec)}/s`;
  }

  function formatEta(seconds: number): string {
    if (!Number.isFinite(seconds) || seconds <= 0) return '';
    if (seconds < 60) return `${Math.ceil(seconds)}s`;
    const mins = Math.floor(seconds / 60);
    const secs = Math.ceil(seconds % 60);
    return `${mins}m ${secs}s`;
  }

  function formatVersion(version: string): string {
    return version.startsWith('v') || version.startsWith('V') ? version : `v${version}`;
  }

  function formatStage(stage: string): string {
    if (!stage) return 'Working…';
    const label = stage.replace(/[-_]+/g, ' ');
    return `${label.charAt(0).toUpperCase()}${label.slice(1)}…`;
  }

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }

  const roleLabel = $derived.by(() => {
    const role = item.role?.trim().toLowerCase();
    if (role === 'framework') return 'Framework';
    if (role === 'library') return 'Library';
    return null;
  });

  const isInstalled = $derived(Boolean(item.installed));
  const isDownloading = $derived(
    Boolean(item.progress) && (!item.opStage || item.opStage === 'downloading')
  );
  const showProgress = $derived(isDownloading || (item.busy && Boolean(item.opStage)));
  const showCancel = $derived(item.busy && isDownloading);
  const showUpdate = $derived(
    !item.busy && isInstalled && item.hasUpdate && !item.unsupportedStrategy
  );
  const showRepair = $derived(
    !item.busy && isInstalled && (item.status === 'drifted' || item.status === 'missing-vault')
  );

  const progressPercent = $derived.by(() => {
    if (item.progress && Number.isFinite(item.progress.percent)) {
      return Math.min(100, Math.max(0, item.progress.percent));
    }
    return 0;
  });

  const isIndeterminate = $derived(showProgress && !isDownloading);

  const progressSpeed = $derived(
    item.progress ? formatSpeed(item.progress.speedBytesPerSec) : ''
  );
  const progressEta = $derived(item.progress ? formatEta(item.progress.etaSeconds) : '');

  const idleMeta = $derived.by(() => {
    if (isInstalled) {
      return formatVersion(item.installedVersion || item.version);
    }
    const size = item.catalogMod?.download.size;
    if (size && size > 0) {
      return formatBytes(size);
    }
    return formatVersion(item.version);
  });

  const summaryText = $derived(
    item.summary || (item.unlisted ? 'Removed from catalog · still managed locally' : '')
  );

  const hasBadges = $derived(
    Boolean(roleLabel) ||
      (isInstalled && item.hasUpdate) ||
      item.status === 'drifted' ||
      item.status === 'missing-vault' ||
      item.unlisted ||
      item.unsupportedStrategy
  );

  const reduced = $derived(prefersReducedMotion());
</script>

<article
  class="rs-mod-row {isInstalled && item.enabled ? 'rs-mod-row--enabled' : ''} {selected
    ? 'rs-mod-row--selected'
    : ''}"
  data-selected={selected ? 'true' : undefined}
  data-enabled={isInstalled && item.enabled ? 'true' : undefined}
  data-mod-id={item.id}
>
  <button
    type="button"
    class="rs-mod-row-main"
    aria-label="Inspect {item.name}"
    aria-pressed={selected}
    onclick={() => onSelect(item.id)}
  >
    <div class="rs-mod-card-head">
      <span class="rs-mod-title text-card-title">{item.name}</span>
      <span class="rs-mod-chevron" aria-hidden="true">
        <ChevronRight size={16} strokeWidth={1.75} />
      </span>
    </div>

    {#if hasBadges}
      <div class="rs-mod-badges">
        {#if roleLabel}
          <Badge tone="neutral">{roleLabel}</Badge>
        {/if}

        {#if isInstalled && item.hasUpdate}
          <Badge tone="warning">
            <span class="tabular-nums">
              Update {item.installedVersion || item.installed?.version} → {item.version}
            </span>
          </Badge>
        {/if}

        {#if item.status === 'drifted'}
          <Badge tone="warning">
            <TriangleAlert size={11} strokeWidth={1.75} aria-hidden="true" />
            <span>Drifted</span>
          </Badge>
        {:else if item.status === 'missing-vault'}
          <Badge tone="danger">
            <TriangleAlert size={11} strokeWidth={1.75} aria-hidden="true" />
            <span>Vault missing</span>
          </Badge>
        {/if}

        {#if item.unlisted}
          <Badge tone="warning">Unlisted</Badge>
        {/if}

        {#if item.unsupportedStrategy}
          <Badge tone="warning">Requires a newer version of Rainstaller</Badge>
        {/if}
      </div>
    {/if}

    {#if summaryText}
      <p class="rs-mod-summary text-body-secondary">{summaryText}</p>
    {/if}
  </button>

  <div class="rs-mod-footer">
    <div class="rs-mod-meta-cluster">
      {#if isDownloading}
        <div class="rs-progress-meta text-meta-mono">
          <span class="rs-progress-pct tabular-nums">{Math.round(progressPercent)}%</span>
          {#if progressSpeed}
            <span class="tabular-nums">{progressSpeed}</span>
          {/if}
          {#if progressEta}
            <span class="tabular-nums">{progressEta}</span>
          {/if}
        </div>
      {:else if item.busy && item.opStage}
        <span class="rs-mod-stage text-meta-mono">{item.opMessage || formatStage(item.opStage)}</span>
      {:else}
        <span class="rs-meta-pill text-meta-mono tabular-nums">{idleMeta}</span>
        {#if item.author}
          <span class="rs-mod-author" title={item.author}>{item.author}</span>
        {/if}
      {/if}
    </div>

    <div class="rs-mod-controls">
      {#if showCancel}
        <Button
          variant="ghost"
          size="sm"
          aria-label="Cancel {item.name}"
          onclick={(event) => {
            event.stopPropagation();
            onCancel(item.id);
          }}
        >
          Cancel
        </Button>
      {:else}
        {#if showUpdate}
          <Button
            variant="secondary"
            size="sm"
            aria-label="Update {item.name}"
            onclick={(event) => {
              event.stopPropagation();
              onUpdate(item.id);
            }}
          >
            Update
          </Button>
        {/if}

        {#if showRepair}
          <Button
            variant="secondary"
            size="sm"
            aria-label="Repair {item.name}"
            onclick={(event) => {
              event.stopPropagation();
              onRepair(item.id);
            }}
          >
            Repair
          </Button>
        {/if}
      {/if}

      {#if isInstalled}
        <Switch
          checked={item.enabled}
          busy={item.busy}
          disabled={item.unsupportedStrategy && !item.enabled}
          ariaLabel="Toggle {item.name}"
          onCheckedChange={(checked) => onToggle(item.id, checked)}
        />
      {:else if !showCancel}
        <Button
          variant="primary"
          size="sm"
          disabled={item.unsupportedStrategy || item.busy}
          aria-label="Install {item.name}"
          onclick={(event) => {
            event.stopPropagation();
            onInstall(item.id);
          }}
        >
          Install
        </Button>
      {/if}
    </div>
  </div>

  {#if showProgress}
    <div
      class="rs-progress-track"
      role="progressbar"
      aria-label="{item.name} progress"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={isIndeterminate ? undefined : Math.round(progressPercent)}
      transition:slide={{ duration: reduced ? 0 : 200, easing: quintOut }}
    >
      <div
        class="rs-progress-fill {isIndeterminate ? 'rs-progress-fill--indeterminate' : ''}"
        style={isIndeterminate ? undefined : `width: ${progressPercent}%`}
      ></div>
    </div>
  {/if}
</article>

<style>
  .rs-mod-row {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 158px;
    border: 1px solid var(--border);
    border-radius: 16px;
    background-color: var(--bg-glass-card);
    backdrop-filter: blur(var(--glass-blur-sm)) saturate(130%);
    -webkit-backdrop-filter: blur(var(--glass-blur-sm)) saturate(130%);
    box-shadow: var(--shadow-glass-card);
    overflow: hidden;
    transition:
      transform 260ms var(--ease-spring),
      background-color 220ms var(--ease-fluid),
      border-color 220ms var(--ease-fluid),
      box-shadow 260ms var(--ease-fluid);
  }

  .rs-mod-row--enabled {
    background-image: radial-gradient(
      circle at 100% 0%,
      rgba(230, 255, 252, 0.09),
      transparent 56%
    );
    border-color: rgba(230, 255, 252, 0.2);
    box-shadow: var(--shadow-glass-card-enabled);
  }

  .rs-mod-row:hover {
    transform: translateY(-3px) scale(1.006);
    background-color: var(--bg-glass-card-hover);
    border-color: var(--border-strong);
    box-shadow: var(--shadow-glass-card-hover);
  }

  .rs-mod-row--selected,
  .rs-mod-row--selected:hover {
    background-color: color-mix(in srgb, var(--bg-glass-card-hover) 90%, var(--brand));
    border-color: rgba(230, 255, 252, 0.3);
    box-shadow: var(--shadow-glass-card-selected);
  }

  .rs-mod-row-main {
    display: flex;
    flex-direction: column;
    gap: 8px;
    flex: 1;
    width: 100%;
    min-width: 0;
    padding: 18px 20px 14px;
    border: 0;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }

  .rs-mod-row-main:focus-visible {
    outline: 2px solid var(--brand);
    outline-offset: -3px;
    border-radius: 14px 14px 0 0;
  }

  .rs-mod-card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-width: 0;
  }

  .rs-mod-title {
    color: var(--text-primary);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-mod-badges {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .rs-mod-summary {
    margin: 0;
    color: var(--text-secondary);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .rs-mod-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 18px;
    border-top: 1px solid var(--border);
    background-color: var(--bg-glass-subtle);
  }

  .rs-mod-meta-cluster {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
  }

  .rs-meta-pill {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    flex-shrink: 0;
    border: 1px solid var(--border);
    border-radius: 9999px;
    background-color: var(--bg-glass-subtle);
    color: var(--text-secondary);
    white-space: nowrap;
  }

  .rs-mod-author {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    line-height: 16px;
    color: var(--text-muted);
  }

  .rs-mod-stage {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary);
  }

  .rs-mod-controls {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .rs-progress-meta {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .rs-progress-pct {
    color: var(--brand);
    font-weight: 500;
  }

  .rs-mod-chevron {
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    color: var(--text-muted);
    pointer-events: none;
    transition: transform 240ms var(--ease-spring), color 200ms var(--ease-fluid);
  }

  .rs-mod-row:hover .rs-mod-chevron,
  .rs-mod-row--selected .rs-mod-chevron {
    color: var(--brand);
    transform: translateX(3px);
  }

  .rs-progress-track {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background-color: var(--bg-glass-subtle);
    overflow: hidden;
  }

  .rs-progress-fill {
    height: 100%;
    background-color: var(--brand);
    transition: width 120ms ease-out;
  }

  .rs-progress-fill--indeterminate {
    width: 35%;
    animation: rs-indeterminate 1.2s ease-in-out infinite;
  }

  @keyframes rs-indeterminate {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(320%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .rs-mod-row:hover {
      transform: none;
    }
  }
</style>
