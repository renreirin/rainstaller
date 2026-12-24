<script lang="ts">
  import { tick } from 'svelte';
  import { fade, scale } from 'svelte/transition';
  import { backOut, quintOut } from 'svelte/easing';
  import X from '@lucide/svelte/icons/x';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import Wrench from '@lucide/svelte/icons/wrench';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Badge from './ui/Badge.svelte';
  import Button from './ui/Button.svelte';
  import Switch from './ui/Switch.svelte';
  import type { MergedModItem, VerifyResult } from '../types/models';

  interface Props {
    item: MergedModItem | null;
    allMods: MergedModItem[];
    verifyResult?: VerifyResult | null;
    onClose: () => void;
    onSelectMod: (modId: string) => void;
    onInstall: (modId: string) => void;
    onToggle: (modId: string, enabled: boolean) => void;
    onUpdate: (modId: string) => void;
    onRepair: (modId: string) => void;
    onCancel: (modId: string) => void;
    onVerify: (modId: string) => void;
    onUninstall: (modId: string) => void;
  }

  let {
    item,
    allMods,
    verifyResult = null,
    onClose,
    onSelectMod,
    onInstall,
    onToggle,
    onUpdate,
    onRepair,
    onCancel,
    onVerify,
    onUninstall
  }: Props = $props();

  let filesOpen = $state(false);
  let lastModId = $state<string | null>(null);
  let modalEl = $state<HTMLElement | undefined>(undefined);
  let previouslyFocused: HTMLElement | null = null;

  $effect(() => {
    const nextId = item?.id ?? null;
    const wasOpen = lastModId !== null;
    const isOpen = nextId !== null;
    if (nextId !== lastModId) {
      filesOpen = false;
      lastModId = nextId;
    }

    if (!wasOpen && isOpen) {
      previouslyFocused =
        typeof document !== 'undefined' && document.activeElement instanceof HTMLElement
          ? document.activeElement
          : null;
      void tick().then(() => {
        modalEl?.focus({ preventScroll: true });
      });
    } else if (wasOpen && !isOpen) {
      previouslyFocused?.focus({ preventScroll: true });
      previouslyFocused = null;
    }
  });

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }

  function formatVersion(version: string): string {
    return version.startsWith('v') || version.startsWith('V') ? version : `v${version}`;
  }

  function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
    if (bytes < 1024) return `${Math.round(bytes)} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatStage(stage: string): string {
    if (!stage) return 'Working…';
    const label = stage.replace(/[-_]+/g, ' ');
    return `${label.charAt(0).toUpperCase()}${label.slice(1)}…`;
  }

  function resolveDep(depId: string): {
    id: string;
    name: string;
    status: 'Enabled' | 'Disabled' | 'Not Installed';
  } {
    const mod = allMods.find((m) => m.id === depId);
    if (!mod || !mod.installed) {
      return { id: depId, name: mod?.name ?? depId, status: 'Not Installed' };
    }
    return {
      id: depId,
      name: mod.name,
      status: mod.enabled ? 'Enabled' : 'Disabled'
    };
  }

  const reduced = $derived(prefersReducedMotion());
  const isInstalled = $derived(Boolean(item?.installed));
  const isDownloading = $derived(
    Boolean(item?.progress) && (!item?.opStage || item.opStage === 'downloading')
  );
  const progressPercent = $derived.by(() => {
    if (item?.progress && Number.isFinite(item.progress.percent)) {
      return Math.min(100, Math.max(0, item.progress.percent));
    }
    return 0;
  });
  const roleLabel = $derived.by(() => {
    const role = item?.role?.trim().toLowerCase();
    if (role === 'framework') return 'Framework';
    if (role === 'library') return 'Library';
    return null;
  });
  const statusBadge = $derived.by<{
    label: string;
    tone: 'neutral' | 'success' | 'warning' | 'danger';
  }>(() => {
    if (!item || !item.installed) return { label: 'Not Installed', tone: 'neutral' };
    if (item.status === 'missing-vault') return { label: 'Vault missing', tone: 'danger' };
    if (item.status === 'drifted') return { label: 'Drifted', tone: 'warning' };
    if (item.enabled) return { label: 'Enabled', tone: 'success' };
    return { label: 'Disabled', tone: 'neutral' };
  });
  const deployedFiles = $derived(item?.installed?.files ?? []);
  const dependencies = $derived((item?.requires ?? []).map(resolveDep));
</script>

{#if item}
  <div class="rs-drawer-layer">
    <button
      type="button"
      class="rs-drawer-backdrop"
      data-testid="mod-drawer-backdrop"
      tabindex="-1"
      aria-label="Close details"
      onclick={onClose}
      transition:fade={{ duration: reduced ? 0 : 200 }}
    ></button>

    <aside
      bind:this={modalEl}
      class="rs-drawer"
      tabindex="-1"
      aria-labelledby="rs-drawer-title"
      in:scale={{ start: reduced ? 1 : 0.94, duration: reduced ? 0 : 280, easing: backOut }}
      out:scale={{ start: reduced ? 1 : 0.96, duration: reduced ? 0 : 180, easing: quintOut }}
    >
      <!-- 1. Header -->
      <header class="rs-drawer-section rs-drawer-header">
        <div class="rs-drawer-header-text">
          <h2 id="rs-drawer-title" class="rs-drawer-title text-drawer-title">{item.name}</h2>

          <div class="rs-drawer-meta text-body-secondary">
            {#if item.author}
              <span>by {item.author}</span>
              <span class="rs-meta-sep" aria-hidden="true">·</span>
            {/if}
            <span class="text-meta-mono tabular-nums">
              {#if isInstalled && item.hasUpdate}
                {formatVersion(item.installedVersion || item.version)} → {formatVersion(item.version)}
              {:else}
                {formatVersion(item.installedVersion || item.version)}
              {/if}
            </span>
          </div>

          <div class="rs-drawer-badges">
            <Badge tone={statusBadge.tone}>{statusBadge.label}</Badge>
            {#if roleLabel}
              <Badge tone="neutral">{roleLabel}</Badge>
            {/if}
            {#if item.unlisted}
              <Badge tone="warning">Unlisted</Badge>
            {/if}
            {#if item.unsupportedStrategy}
              <Badge tone="warning">Requires a newer version of Rainstaller</Badge>
            {/if}
          </div>
        </div>

        <button
          type="button"
          class="rs-drawer-close"
          aria-label="Close drawer"
          onclick={onClose}
        >
          <X size={16} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </header>

      <div class="rs-drawer-scroll scroll-stable">
        <!-- 2. Primary Action Bar -->
        <section class="rs-drawer-section rs-drawer-actions">
          <div class="rs-action-row">
            {#if isInstalled}
              <div class="rs-toggle-group">
                <Switch
                  checked={item.enabled}
                  busy={item.busy}
                  disabled={item.unsupportedStrategy && !item.enabled}
                  ariaLabel="Toggle {item.name}"
                  onCheckedChange={(checked) => onToggle(item.id, checked)}
                />
                <span class="rs-toggle-label text-body-secondary">
                  {item.enabled ? 'Enabled' : 'Disabled'}
                </span>
              </div>
            {/if}

            <div class="rs-primary-action-group">
              {#if item.busy && isDownloading}
                <Button variant="ghost" size="sm" onclick={() => onCancel(item.id)}>
                  Cancel
                </Button>
              {:else if !isInstalled}
                <Button
                  variant="primary"
                  size="sm"
                  disabled={item.unsupportedStrategy || item.busy}
                  onclick={() => onInstall(item.id)}
                >
                  Install
                </Button>
              {:else if item.hasUpdate && !item.unsupportedStrategy}
                <Button
                  variant="primary"
                  size="sm"
                  disabled={item.busy}
                  onclick={() => onUpdate(item.id)}
                >
                  Update
                </Button>
              {:else if item.status === 'drifted' || item.status === 'missing-vault'}
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={item.busy}
                  onclick={() => onRepair(item.id)}
                >
                  Repair
                </Button>
              {/if}
            </div>
          </div>

          {#if isDownloading || (item.busy && item.opStage)}
            <div class="rs-drawer-progress">
              <div class="rs-drawer-progress-meta text-meta-mono">
                <span>
                  {#if isDownloading}
                    Downloading…
                  {:else}
                    {item.opMessage || formatStage(item.opStage || '')}
                  {/if}
                </span>
                {#if isDownloading}
                  <span class="rs-drawer-progress-pct tabular-nums">
                    {Math.round(progressPercent)}%
                  </span>
                {/if}
              </div>
              <div
                class="rs-progress-track"
                role="progressbar"
                aria-label="{item.name} progress"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={isDownloading ? Math.round(progressPercent) : undefined}
              >
                <div
                  class="rs-progress-fill {!isDownloading ? 'rs-progress-fill--indeterminate' : ''}"
                  style={isDownloading ? `width: ${progressPercent}%` : undefined}
                ></div>
              </div>
            </div>
          {/if}
        </section>

        <!-- 3. About -->
        <section class="rs-drawer-section">
          <h3 class="rs-section-title text-section-label">About</h3>
          <p class="rs-description text-body-secondary selectable">
            {item.description ||
              item.summary ||
              (item.unlisted
                ? 'Removed from the remote catalog, still managed locally.'
                : 'No description provided.')}
          </p>

          {#if item.tags.length > 0}
            <div class="rs-tag-list">
              {#each item.tags as tag (tag)}
                <Badge tone="neutral">{tag}</Badge>
              {/each}
            </div>
          {/if}
        </section>

        <!-- 4. Dependencies -->
        <section class="rs-drawer-section">
          <h3 class="rs-section-title text-section-label">Dependencies</h3>
          {#if dependencies.length === 0}
            <p class="rs-muted-note text-body-secondary">No dependencies required.</p>
          {:else}
            <ul class="rs-dep-list">
              {#each dependencies as dep (dep.id)}
                <li>
                  <button
                    type="button"
                    class="rs-dep-item"
                    onclick={() => onSelectMod(dep.id)}
                  >
                    <span
                      class="rs-dep-dot {dep.status === 'Enabled'
                        ? 'rs-dep-dot--enabled'
                        : dep.status === 'Disabled'
                          ? 'rs-dep-dot--disabled'
                          : 'rs-dep-dot--missing'}"
                      aria-hidden="true"
                    ></span>
                    <span class="rs-dep-name">{dep.name}</span>
                    <span class="rs-dep-status text-body-secondary">{dep.status}</span>
                    <ChevronRight
                      size={14}
                      strokeWidth={1.75}
                      class="rs-dep-chevron"
                      aria-hidden="true"
                    />
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>

        <!-- 5. Deployed Files (collapsible) -->
        <section class="rs-drawer-section">
          <button
            type="button"
            class="rs-collapse-trigger"
            aria-expanded={filesOpen}
            onclick={() => (filesOpen = !filesOpen)}
          >
            <span class="rs-collapse-label">
              <span class="rs-section-title text-section-label">Deployed Files</span>
              <span class="rs-file-count text-meta-mono tabular-nums">{deployedFiles.length}</span>
            </span>
            {#if filesOpen}
              <ChevronDown size={15} strokeWidth={1.75} class="rs-collapse-icon" aria-hidden="true" />
            {:else}
              <ChevronRight size={15} strokeWidth={1.75} class="rs-collapse-icon" aria-hidden="true" />
            {/if}
          </button>

          {#if filesOpen}
            {#if !isInstalled}
              <p class="rs-muted-note text-body-secondary rs-files-empty">Not installed yet.</p>
            {:else if deployedFiles.length === 0}
              <p class="rs-muted-note text-body-secondary rs-files-empty">
                No managed files recorded.
              </p>
            {:else}
              <ul class="rs-file-list">
                {#each deployedFiles as file (file.relPath)}
                  <li class="rs-file-item">
                    <span class="rs-file-path text-meta-mono selectable">{file.relPath}</span>
                    <div class="rs-file-meta">
                      <span class="rs-file-size text-meta-mono tabular-nums">
                        {formatBytes(file.size)}
                      </span>
                      {#if file.backedUp}
                        <Badge tone="brand">Backup</Badge>
                      {/if}
                      {#if file.preserve}
                        <Badge tone="success">Preserved</Badge>
                      {/if}
                      {#if file.preservedOnDisable}
                        <Badge tone="warning">Kept on disable</Badge>
                      {/if}
                    </div>
                  </li>
                {/each}
              </ul>
            {/if}
          {/if}
        </section>

        <!-- 6. Danger Zone (installed only) -->
        {#if isInstalled}
          <section class="rs-drawer-section rs-danger-zone">
            <h3 class="rs-section-title text-section-label">Danger Zone</h3>

            {#if verifyResult}
              <div
                class="rs-verify-box {verifyResult.ok && !verifyResult.vaultMissing
                  ? 'rs-verify-box--ok'
                  : 'rs-verify-box--warn'}"
                role="status"
              >
                <div class="rs-verify-header">
                  {#if verifyResult.ok && !verifyResult.vaultMissing}
                    <CircleCheck size={14} strokeWidth={1.75} aria-hidden="true" />
                    <span>All deployed files verified</span>
                  {:else}
                    <TriangleAlert size={14} strokeWidth={1.75} aria-hidden="true" />
                    <span>Integrity issues detected</span>
                  {/if}
                </div>

                {#if verifyResult.vaultMissing}
                  <p class="rs-verify-detail">Vault archive is missing from local storage.</p>
                {/if}
                {#if verifyResult.missing && verifyResult.missing.length > 0}
                  <div class="rs-verify-group">
                    <span class="rs-verify-label">Missing ({verifyResult.missing.length})</span>
                    <ul class="rs-verify-paths">
                      {#each verifyResult.missing as p (p)}
                        <li class="text-meta-mono selectable">{p}</li>
                      {/each}
                    </ul>
                  </div>
                {/if}
                {#if verifyResult.corrupted && verifyResult.corrupted.length > 0}
                  <div class="rs-verify-group">
                    <span class="rs-verify-label">Corrupted ({verifyResult.corrupted.length})</span>
                    <ul class="rs-verify-paths">
                      {#each verifyResult.corrupted as p (p)}
                        <li class="text-meta-mono selectable">{p}</li>
                      {/each}
                    </ul>
                  </div>
                {/if}
                {#if verifyResult.modifiedConfigs && verifyResult.modifiedConfigs.length > 0}
                  <div class="rs-verify-group">
                    <span class="rs-verify-label">
                      Modified configs ({verifyResult.modifiedConfigs.length})
                    </span>
                    <ul class="rs-verify-paths">
                      {#each verifyResult.modifiedConfigs as p (p)}
                        <li class="text-meta-mono selectable">{p}</li>
                      {/each}
                    </ul>
                  </div>
                {/if}
              </div>
            {/if}

            <div class="rs-danger-actions">
              <Button
                variant="secondary"
                size="sm"
                disabled={item.busy}
                onclick={() => onVerify(item.id)}
              >
                <ShieldCheck size={14} strokeWidth={1.75} aria-hidden="true" />
                <span>Verify Integrity</span>
              </Button>
              <Button
                variant="secondary"
                size="sm"
                disabled={item.busy}
                onclick={() => onRepair(item.id)}
              >
                <Wrench size={14} strokeWidth={1.75} aria-hidden="true" />
                <span>Repair from Vault</span>
              </Button>
              <Button
                variant="danger"
                size="sm"
                disabled={item.busy}
                onclick={() => onUninstall(item.id)}
              >
                <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
                <span>Uninstall</span>
              </Button>
            </div>
          </section>
        {/if}
      </div>
    </aside>
  </div>
{/if}

<style>
  .rs-drawer-layer {
    position: fixed;
    inset: 0;
    z-index: 25;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    pointer-events: none;
  }

  .rs-drawer-backdrop {
    position: fixed;
    inset: 0;
    z-index: 25;
    border: 0;
    padding: 0;
    background-color: var(--scrim);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
    pointer-events: auto;
    cursor: default;
  }

  .rs-drawer {
    position: relative;
    z-index: 30;
    display: flex;
    flex-direction: column;
    width: min(560px, calc(100vw - 48px));
    max-height: min(760px, calc(100vh - 56px));
    background-color: var(--bg-glass-elevated);
    backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    -webkit-backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    border: 1px solid var(--glass-rim);
    border-radius: 22px;
    box-shadow: var(--shadow-glass-modal);
    overflow: hidden;
    outline: none;
    pointer-events: auto;
  }

  .rs-drawer-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .rs-drawer-section {
    padding: 18px 24px;
    border-bottom: 1px solid var(--border);
  }

  .rs-drawer-section:last-child {
    border-bottom: 0;
  }

  .rs-drawer-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-shrink: 0;
  }

  .rs-drawer-header-text {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    flex: 1;
  }

  .rs-drawer-title {
    margin: 0;
    color: var(--text-primary);
    overflow-wrap: break-word;
  }

  .rs-drawer-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    color: var(--text-muted);
  }

  .rs-meta-sep {
    opacity: 0.6;
  }

  .rs-drawer-badges {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  .rs-drawer-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex-shrink: 0;
    margin: -2px -4px 0 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  .rs-drawer-close:hover {
    background-color: var(--bg-glass-control);
    color: var(--text-primary);
  }

  .rs-drawer-actions {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .rs-action-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .rs-toggle-group {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .rs-toggle-label {
    color: var(--text-secondary);
  }

  .rs-primary-action-group {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  .rs-drawer-progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rs-drawer-progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    color: var(--text-muted);
  }

  .rs-drawer-progress-pct {
    color: var(--brand);
    font-weight: 500;
  }

  .rs-progress-track {
    width: 100%;
    height: 4px;
    border-radius: 9999px;
    background-color: var(--bg-glass-subtle);
    border: 1px solid var(--border);
    overflow: hidden;
  }

  .rs-progress-fill {
    height: 100%;
    background-color: var(--brand);
    transition: width 120ms ease-out;
  }

  .rs-progress-fill--indeterminate {
    width: 35%;
    animation: rs-drawer-indeterminate 1.2s ease-in-out infinite;
  }

  @keyframes rs-drawer-indeterminate {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(320%);
    }
  }

  .rs-section-title {
    margin: 0 0 8px;
    color: var(--text-muted);
  }

  .rs-description {
    margin: 0;
    color: var(--text-secondary);
    white-space: pre-wrap;
    overflow-wrap: break-word;
  }

  .rs-tag-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
  }

  .rs-muted-note {
    margin: 0;
    color: var(--text-muted);
  }

  .rs-dep-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rs-dep-item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 12px;
    background-color: var(--bg-glass-subtle);
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
    transition:
      background-color 200ms var(--ease-fluid),
      border-color 200ms var(--ease-fluid),
      transform 200ms var(--ease-spring);
  }

  .rs-dep-item:hover {
    background-color: var(--bg-glass-control);
    border-color: var(--border-strong);
    transform: translateX(2px);
  }

  .rs-dep-dot {
    width: 7px;
    height: 7px;
    flex-shrink: 0;
    border-radius: 9999px;
  }

  .rs-dep-dot--enabled {
    background-color: var(--success);
  }

  .rs-dep-dot--disabled {
    background-color: var(--warning);
  }

  .rs-dep-dot--missing {
    background-color: transparent;
    border: 1.5px solid var(--text-muted);
  }

  .rs-dep-name {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-dep-status {
    flex-shrink: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .rs-dep-item :global(.rs-dep-chevron) {
    flex-shrink: 0;
    color: var(--text-muted);
  }

  .rs-collapse-trigger {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: pointer;
    color: var(--text-muted);
  }

  .rs-collapse-trigger .rs-section-title {
    margin: 0;
  }

  .rs-collapse-label {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .rs-file-count {
    padding: 1px 7px;
    border-radius: 9999px;
    background-color: var(--bg-glass-subtle);
    border: 1px solid var(--border);
    font-size: 11px;
    color: var(--text-muted);
  }

  .rs-collapse-trigger :global(.rs-collapse-icon) {
    color: var(--text-muted);
  }

  .rs-files-empty {
    margin-top: 10px;
  }

  .rs-file-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
  }

  .rs-file-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 9px 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background-color: var(--bg-glass-subtle);
  }

  .rs-file-path {
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .rs-file-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }

  .rs-file-size {
    color: var(--text-muted);
    font-size: 11px;
  }

  .rs-verify-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 12px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    font-size: 12px;
    line-height: 17px;
  }

  .rs-verify-box--ok {
    background-color: var(--success-soft);
    color: var(--success);
    border-color: color-mix(in srgb, var(--success) 25%, transparent);
  }

  .rs-verify-box--warn {
    background-color: var(--warning-soft);
    color: var(--warning);
    border-color: color-mix(in srgb, var(--warning) 28%, transparent);
  }

  .rs-verify-header {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 500;
  }

  .rs-verify-detail {
    margin: 0;
  }

  .rs-verify-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .rs-verify-label {
    font-weight: 500;
  }

  .rs-verify-paths {
    margin: 0;
    padding-left: 14px;
    list-style: disc;
  }

  .rs-verify-paths li {
    overflow-wrap: anywhere;
  }

  .rs-danger-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
