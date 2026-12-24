<script lang="ts">
  import { slide } from 'svelte/transition';
  import { cubicOut } from 'svelte/easing';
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

  const reduced = $derived(prefersReducedMotion());
</script>

<div
  class="rs-mod-row {selected ? 'rs-mod-row--selected' : ''}"
  data-selected={selected ? 'true' : undefined}
  data-mod-id={item.id}
>
  <div class="rs-mod-row-inner">
    <button
      type="button"
      class="rs-mod-row-main"
      aria-label="Inspect {item.name}"
      aria-pressed={selected}
      onclick={() => onSelect(item.id)}
    >
      <div class="rs-mod-title-line">
        <span class="rs-mod-title text-row-title">{item.name}</span>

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

      {#if summaryText}
        <p class="rs-mod-summary text-body-secondary">{summaryText}</p>
      {/if}
    </button>

    <div class="rs-mod-controls">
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
        <span class="rs-mod-meta text-meta-mono">{item.opMessage || formatStage(item.opStage)}</span>
      {:else}
        <span class="rs-mod-meta text-meta-mono tabular-nums">{idleMeta}</span>
      {/if}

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

      <span class="rs-mod-chevron" aria-hidden="true">
        <ChevronRight size={15} strokeWidth={1.75} />
      </span>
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
      transition:slide={{ duration: reduced ? 0 : 150, easing: cubicOut }}
    >
      <div
        class="rs-progress-fill {isIndeterminate ? 'rs-progress-fill--indeterminate' : ''}"
        style={isIndeterminate ? undefined : `width: ${progressPercent}%`}
      ></div>
    </div>
  {/if}
</div>

<style>
  .rs-mod-row {
    position: relative;
    min-height: 60px;
    background-color: transparent;
    border-bottom: 1px solid var(--border);
    transition: background-color 120ms ease, box-shadow 120ms ease;
  }

  .rs-mod-row:hover {
    background-color: rgba(230, 255, 252, 0.035);
  }

  .rs-mod-row--selected,
  .rs-mod-row--selected:hover {
    background-color: var(--brand-soft);
    box-shadow:
      inset 0 1px 0 var(--border-strong),
      inset 0 -1px 0 var(--border-strong);
  }

  .rs-mod-row-inner {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 60px;
    padding-right: 14px;
  }

  .rs-mod-row-main {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    flex: 1;
    min-width: 0;
    min-height: 60px;
    padding: 12px 4px 12px 16px;
    border: 0;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }

  .rs-mod-row-main:focus-visible {
    outline: 2px solid var(--brand);
    outline-offset: -2px;
  }

  .rs-mod-title-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    column-gap: 6px;
    row-gap: 4px;
    min-width: 0;
  }

  .rs-mod-title {
    color: var(--text-primary);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-mod-summary {
    margin: 0;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-mod-controls {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
  }

  .rs-mod-meta {
    color: var(--text-muted);
    white-space: nowrap;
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
    color: var(--text-muted);
    pointer-events: none;
    transition: transform 120ms ease, color 120ms ease;
  }

  .rs-mod-row:hover .rs-mod-chevron,
  .rs-mod-row--selected .rs-mod-chevron {
    color: var(--text-secondary);
    transform: translateX(1px);
  }

  .rs-progress-track {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background-color: var(--bg-inset);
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
</style>
