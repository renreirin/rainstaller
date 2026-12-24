<script module lang="ts">
  export interface SidebarGameItem {
    id: string;
    name: string;
    installedCount: number;
    updateCount: number;
  }
</script>

<script lang="ts">
  import Droplets from '@lucide/svelte/icons/droplets';
  import Settings from '@lucide/svelte/icons/settings';
  import ArrowDownToLine from '@lucide/svelte/icons/arrow-down-to-line';
  import type { WorkspaceView } from '../stores/workspace.svelte';

  interface Props {
    games: SidebarGameItem[];
    selectedGameId: string | null;
    view: WorkspaceView;
    activeCount?: number;
    activePercent?: number;
    version?: string;
    onSelectGame: (gameId: string) => void;
    onOpenSettings: () => void;
  }

  let {
    games,
    selectedGameId,
    view,
    activeCount = 0,
    activePercent,
    version = '0.1.0',
    onSelectGame,
    onOpenSettings
  }: Props = $props();

  const displayVersion = $derived(
    version ? (version.startsWith('v') || version.startsWith('V') ? version : `v${version}`) : 'v0.1.0'
  );

  const formattedPercent = $derived.by(() => {
    if (activePercent === undefined || !Number.isFinite(activePercent)) {
      return null;
    }
    return `${Math.round(Math.min(100, Math.max(0, activePercent)))}%`;
  });
</script>

<aside class="rs-sidebar" aria-label="Primary navigation">
  <div class="rs-brand">
    <span class="rs-brand-mark" aria-hidden="true">
      <Droplets size={16} strokeWidth={1.75} />
    </span>
    <span class="rs-brand-name">Rainstaller</span>
  </div>

  <nav class="rs-sidebar-nav" aria-label="Games">
    <div class="rs-section-header text-section-label">Games</div>

    {#if games.length === 0}
      <p class="rs-empty-hint text-body-secondary">No games in catalog</p>
    {:else}
      <ul class="rs-game-list">
        {#each games as game (game.id)}
          <li>
            <button
              type="button"
              class="rs-nav-item {view === 'game' && selectedGameId === game.id ? 'rs-nav-item--active' : ''}"
              aria-current={view === 'game' && selectedGameId === game.id ? 'page' : undefined}
              onclick={() => onSelectGame(game.id)}
            >
              <span
                class="rs-nav-dot {view === 'game' && selectedGameId === game.id ? 'rs-nav-dot--active' : ''}"
                aria-hidden="true"
              ></span>
              <span class="rs-nav-label text-row-title">{game.name}</span>
              <span class="rs-nav-meta">
                {#if game.updateCount > 0}
                  <span
                    class="rs-update-dot"
                    title="{game.updateCount} update{game.updateCount === 1 ? '' : 's'} available"
                  >
                    <span class="rs-sr-only">
                      {game.updateCount} update{game.updateCount === 1 ? '' : 's'} available
                    </span>
                  </span>
                {/if}
                <span class="rs-nav-count text-meta-mono tabular-nums">
                  {game.installedCount > 0 ? game.installedCount : '—'}
                </span>
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    <!-- Future extension slot: Tools section -->
  </nav>

  <footer class="rs-sidebar-footer">
    {#if activeCount > 0}
      <div class="rs-active-pill" role="status" aria-live="polite">
        <span class="rs-active-pill-left">
          <ArrowDownToLine size={13} strokeWidth={1.75} aria-hidden="true" />
          <span class="tabular-nums">{activeCount} active</span>
        </span>
        {#if formattedPercent !== null}
          <span class="rs-active-pill-pct text-meta-mono tabular-nums">{formattedPercent}</span>
        {/if}
      </div>
    {/if}

    <div class="rs-footer-row">
      <button
        type="button"
        class="rs-nav-item rs-settings-btn {view === 'settings' ? 'rs-nav-item--active' : ''}"
        aria-current={view === 'settings' ? 'page' : undefined}
        onclick={onOpenSettings}
      >
        <Settings size={15} strokeWidth={1.75} aria-hidden="true" />
        <span class="rs-nav-label text-row-title">Settings</span>
      </button>
      <span class="rs-version text-meta-mono tabular-nums">{displayVersion}</span>
    </div>
  </footer>
</aside>

<style>
  .rs-sidebar {
    display: flex;
    flex-direction: column;
    width: 252px;
    height: 100%;
    flex-shrink: 0;
    border: 1px solid var(--glass-rim);
    border-radius: 20px;
    background-color: var(--bg-glass-elevated);
    backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    -webkit-backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    box-shadow: var(--shadow-glass-modal);
    overflow: hidden;
  }

  .rs-brand {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 70px;
    flex-shrink: 0;
    padding: 0 20px;
    border-bottom: 1px solid var(--border);
  }

  .rs-brand-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex-shrink: 0;
    border: 1px solid var(--border-strong);
    border-radius: 11px;
    background-color: var(--bg-glass-control);
    box-shadow: var(--shadow-glass-sm);
    color: var(--brand);
  }

  .rs-brand-name {
    font-size: 16px;
    line-height: 22px;
    font-weight: 600;
    letter-spacing: -0.02em;
    color: var(--text-primary);
  }

  .rs-sidebar-nav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 18px 14px;
  }

  .rs-section-header {
    padding: 0 10px 10px;
    color: var(--text-muted);
  }

  .rs-empty-hint {
    margin: 4px 10px 0;
    color: var(--text-muted);
  }

  .rs-game-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rs-nav-item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 42px;
    padding: 9px 14px;
    border: 1px solid transparent;
    border-radius: 12px;
    background-color: transparent;
    color: var(--text-secondary);
    text-align: left;
    cursor: pointer;
    transition:
      background-color 200ms var(--ease-fluid),
      border-color 200ms var(--ease-fluid),
      box-shadow 220ms var(--ease-fluid),
      color 180ms var(--ease-fluid),
      transform 220ms var(--ease-spring);
  }

  .rs-nav-item:hover:not(.rs-nav-item--active) {
    background-color: var(--bg-glass-control);
    color: var(--text-primary);
    transform: translateX(2px);
  }

  .rs-nav-item:active {
    transform: scale(0.985);
  }

  .rs-nav-item--active {
    background-color: var(--bg-glass-control-hover);
    border-color: var(--border-strong);
    box-shadow: var(--shadow-glass-sm);
    color: var(--text-primary);
  }

  .rs-nav-item--active:hover {
    background-color: var(--brand-soft-hover);
  }

  .rs-nav-dot {
    width: 7px;
    height: 7px;
    flex-shrink: 0;
    border-radius: 9999px;
    background-color: transparent;
    transition:
      background-color 220ms var(--ease-fluid),
      box-shadow 240ms var(--ease-fluid),
      transform 240ms var(--ease-spring);
  }

  .rs-nav-dot--active {
    background-color: var(--brand);
    box-shadow: 0 0 10px var(--brand-glow);
    transform: scale(1.1);
  }

  .rs-nav-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-nav-meta {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .rs-update-dot {
    width: 6px;
    height: 6px;
    border-radius: 9999px;
    background-color: var(--warning);
  }

  .rs-nav-count {
    color: var(--text-muted);
    min-width: 14px;
    text-align: right;
  }

  .rs-nav-item--active .rs-nav-count {
    color: var(--text-secondary);
  }

  .rs-sidebar-footer {
    display: flex;
    flex-direction: column;
    gap: 10px;
    flex-shrink: 0;
    padding: 14px;
    border-top: 1px solid var(--border);
  }

  .rs-active-pill {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 9px 12px;
    border: 1px solid var(--glass-rim);
    border-radius: 12px;
    background-color: var(--bg-glass);
    backdrop-filter: blur(var(--glass-blur));
    -webkit-backdrop-filter: blur(var(--glass-blur));
    box-shadow: inset 0 1px 0 rgba(230, 255, 252, 0.1);
    color: var(--brand);
    font-size: 12px;
    line-height: 16px;
    font-weight: 500;
  }

  .rs-active-pill-left {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .rs-active-pill-pct {
    color: var(--brand);
    font-weight: 500;
  }

  .rs-footer-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .rs-settings-btn {
    flex: 1;
    min-width: 0;
  }

  .rs-version {
    flex-shrink: 0;
    padding-right: 4px;
    color: var(--text-muted);
  }

  .rs-sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
</style>
