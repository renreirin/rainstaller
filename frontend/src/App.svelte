<script lang="ts">
  import { onMount } from 'svelte';
  import { fly } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { quintOut } from 'svelte/easing';
  import WifiOff from '@lucide/svelte/icons/wifi-off';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import X from '@lucide/svelte/icons/x';
  import Sidebar, { type SidebarGameItem } from './lib/components/Sidebar.svelte';
  import GameHeader from './lib/components/GameHeader.svelte';
  import ModToolbar from './lib/components/ModToolbar.svelte';
  import ModRow from './lib/components/ModRow.svelte';
  import ModDrawer from './lib/components/ModDrawer.svelte';
  import ActionDialog from './lib/components/ActionDialog.svelte';
  import SettingsView from './lib/components/SettingsView.svelte';
  import Button from './lib/components/ui/Button.svelte';
  import { api, parseAppError } from './lib/api/bridge';
  import { catalogStore } from './lib/stores/catalog.svelte';
  import { workspaceStore } from './lib/stores/workspace.svelte';
  import { modsStore } from './lib/stores/mods.svelte';
  import { settingsStore } from './lib/stores/settings.svelte';
  import { updaterStore } from './lib/stores/updater.svelte';
  import type { DetectResult } from './lib/types/models';

  let detectResults = $state<Record<string, DetectResult>>({});
  let overrideVerified = $state<Record<string, boolean>>({});
  let initializing = $state(true);
  let updatingAll = $state(false);
  let dismissedSchemaError = $state<string | null>(null);
  let dismissedCatalogError = $state<string | null>(null);
  let modToolbarRef = $state<{ focusSearch: () => void } | undefined>(undefined);

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }

  function isEditableTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    const tag = target.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
    return target.isContentEditable;
  }

  async function refreshGameFolderStatus(gameId: string): Promise<void> {
    try {
      const detected = await api.detectGameFolder(gameId);
      detectResults[gameId] = detected;
    } catch {
      // Leave prior detection intact if probe fails.
    }

    if (settingsStore.settings.gameFolders[gameId]) {
      try {
        overrideVerified[gameId] = await api.verifyGameFolder(gameId);
      } catch {
        overrideVerified[gameId] = false;
      }
    } else {
      delete overrideVerified[gameId];
    }
  }

  async function loadAllGames(): Promise<void> {
    const games = catalogStore.catalog?.games ?? [];
    if (games.length === 0) return;

    const currentValid =
      workspaceStore.selectedGameId &&
      games.some((g) => g.id === workspaceStore.selectedGameId);

    if (!currentValid) {
      if (workspaceStore.view === 'game') {
        workspaceStore.selectGame(games[0].id);
      } else {
        workspaceStore.selectedGameId = games[0].id;
      }
    }

    await Promise.allSettled(
      games.flatMap((game) => [
        refreshGameFolderStatus(game.id),
        modsStore.loadGameState(game.id)
      ])
    );
  }

  async function initializeApp(): Promise<void> {
    try {
      await settingsStore.load();
      await catalogStore.load(false);
    } finally {
      initializing = false;
    }
    await Promise.allSettled([catalogStore.loadMeta(), loadAllGames()]);
  }

  async function handleRefreshCatalog(): Promise<void> {
    dismissedSchemaError = null;
    dismissedCatalogError = null;
    await catalogStore.load(true);
    await Promise.allSettled([catalogStore.loadMeta(), loadAllGames()]);
  }

  function handleOpenSettings(): void {
    workspaceStore.openSettings();
    void settingsStore.loadStorageStats();
    void catalogStore.loadMeta();
  }

  async function handleOpenFolder(path: string): Promise<void> {
    if (!path) return;
    try {
      await api.openFolder(path);
    } catch (err) {
      modsStore.lastError = parseAppError(err);
    }
  }

  async function handlePickGameFolder(gameId: string): Promise<void> {
    const game = catalogStore.catalog?.games.find((g) => g.id === gameId);
    let chosen = '';
    try {
      chosen = await api.chooseFolder(`Select ${game?.name ?? 'game'} folder`);
    } catch {
      return;
    }
    if (!chosen) return;
    const ok = await settingsStore.setGameFolder(gameId, chosen);
    if (ok) {
      await Promise.allSettled([
        refreshGameFolderStatus(gameId),
        modsStore.loadGameState(gameId)
      ]);
    }
  }

  async function handleResetGameFolder(gameId: string): Promise<void> {
    const ok = await settingsStore.resetGameFolder(gameId);
    if (ok) {
      await Promise.allSettled([
        refreshGameFolderStatus(gameId),
        modsStore.loadGameState(gameId)
      ]);
    }
  }

  async function handleConfirmFolderSwitch(
    gameId: string,
    targetPath: string | null
  ): Promise<void> {
    const ok = await modsStore.disableAllAndSwitchFolder(gameId, targetPath);
    if (ok) {
      await refreshGameFolderStatus(gameId);
    }
  }

  async function handlePickVaultRoot(): Promise<void> {
    let chosen = '';
    try {
      chosen = await api.chooseFolder('Select mod vault storage folder');
    } catch {
      return;
    }
    if (!chosen) return;
    await settingsStore.setVaultRoot(chosen);
  }

  async function handleClearOrphanCache(): Promise<void> {
    await settingsStore.clearOrphanCache();
  }

  async function handleUpdateAll(): Promise<void> {
    if (!workspaceStore.selectedGameId || updatingAll) return;
    updatingAll = true;
    try {
      await modsStore.updateAll(workspaceStore.selectedGameId);
    } finally {
      updatingAll = false;
    }
  }

  onMount(() => {
    const unsubCatalog = catalogStore.init();
    const unsubMods = modsStore.init();
    const unsubSettings = settingsStore.init();
    let unsubUpdater: (() => void) | null = null;
    let disposed = false;

    void updaterStore.init().then((fn) => {
      if (disposed) {
        fn();
      } else {
        unsubUpdater = fn;
      }
    });

    void initializeApp();

    const handleKeydown = (event: KeyboardEvent) => {
      if (event.isComposing) return;

      if (event.ctrlKey && !event.altKey && !event.metaKey) {
        if (event.key === ',') {
          event.preventDefault();
          handleOpenSettings();
          return;
        }
        if (event.key === 'r' || event.key === 'R') {
          event.preventDefault();
          void handleRefreshCatalog();
          return;
        }
        if (event.key >= '1' && event.key <= '9') {
          const index = Number(event.key) - 1;
          const targetGame = catalogStore.catalog?.games[index];
          if (targetGame) {
            event.preventDefault();
            workspaceStore.selectGame(targetGame.id);
          }
          return;
        }
      }

      if (
        event.key === '/' &&
        !event.ctrlKey &&
        !event.altKey &&
        !event.metaKey &&
        !isEditableTarget(event.target) &&
        workspaceStore.view === 'game'
      ) {
        event.preventDefault();
        modToolbarRef?.focusSearch();
        return;
      }

      if (event.key === 'Escape') {
        if (event.defaultPrevented) return;
        if (modsStore.pendingDialog) {
          event.preventDefault();
          modsStore.dismissDialog();
        } else if (workspaceStore.drawerModId) {
          event.preventDefault();
          workspaceStore.closeDrawer();
        }
      }
    };

    window.addEventListener('keydown', handleKeydown);

    return () => {
      disposed = true;
      window.removeEventListener('keydown', handleKeydown);
      unsubCatalog();
      unsubMods();
      unsubSettings();
      unsubUpdater?.();
    };
  });

  const reduced = $derived(prefersReducedMotion());
  const games = $derived(catalogStore.catalog?.games ?? []);

  const sidebarGames = $derived<SidebarGameItem[]>(
    games.map((game) => {
      const merged = modsStore.getMergedMods(game.id);
      return {
        id: game.id,
        name: game.name,
        installedCount: merged.filter((m) => Boolean(m.installed)).length,
        updateCount: merged.filter((m) => Boolean(m.installed) && m.hasUpdate).length
      };
    })
  );

  const activeCount = $derived.by(() => {
    const ids = new Set<string>([
      ...Object.keys(modsStore.activeOps),
      ...Object.keys(modsStore.activeDownloads)
    ]);
    return ids.size;
  });

  const activePercent = $derived.by<number | undefined>(() => {
    const downloads = Object.values(modsStore.activeDownloads);
    if (downloads.length === 0) return undefined;
    const sum = downloads.reduce((acc, d) => acc + (Number.isFinite(d.percent) ? d.percent : 0), 0);
    return sum / downloads.length;
  });

  const selectedGame = $derived(
    games.find((g) => g.id === workspaceStore.selectedGameId) ?? null
  );

  const currentMergedMods = $derived(
    selectedGame ? modsStore.getMergedMods(selectedGame.id) : []
  );

  const installedCount = $derived(
    currentMergedMods.filter((m) => Boolean(m.installed)).length
  );
  const updateCount = $derived(
    currentMergedMods.filter((m) => Boolean(m.installed) && m.hasUpdate).length
  );

  const filteredMods = $derived.by(() => {
    const query = workspaceStore.searchQuery.trim().toLowerCase();
    return currentMergedMods.filter((mod) => {
      if (workspaceStore.filter === 'installed' && !mod.installed) return false;
      if (workspaceStore.filter === 'updates' && (!mod.installed || !mod.hasUpdate)) {
        return false;
      }
      if (!query) return true;
      return (
        mod.name.toLowerCase().includes(query) ||
        mod.summary.toLowerCase().includes(query) ||
        (mod.author?.toLowerCase().includes(query) ?? false) ||
        mod.id.toLowerCase().includes(query) ||
        mod.tags.some((t) => t.toLowerCase().includes(query))
      );
    });
  });

  const currentFolderPath = $derived.by(() => {
    if (!selectedGame) return '';
    return (
      settingsStore.settings.gameFolders[selectedGame.id] ||
      detectResults[selectedGame.id]?.path ||
      ''
    );
  });

  const currentFolderVerified = $derived.by(() => {
    if (!selectedGame) return false;
    if (settingsStore.settings.gameFolders[selectedGame.id]) {
      return Boolean(overrideVerified[selectedGame.id]);
    }
    return Boolean(detectResults[selectedGame.id]?.verified);
  });

  const drawerMod = $derived(
    workspaceStore.drawerModId
      ? (currentMergedMods.find((m) => m.id === workspaceStore.drawerModId) ?? null)
      : null
  );

  const drawerVerifyResult = $derived(
    drawerMod ? (modsStore.verifyResults[`${drawerMod.gameId}:${drawerMod.id}`] ?? null) : null
  );

  const hasActiveFilters = $derived(
    workspaceStore.filter !== 'all' || workspaceStore.searchQuery.trim().length > 0
  );
  const showSchemaBanner = $derived(
    Boolean(catalogStore.schemaError) && catalogStore.schemaError !== dismissedSchemaError
  );
  const showCatalogErrorBanner = $derived(
    Boolean(catalogStore.error) &&
      !catalogStore.schemaError &&
      Boolean(catalogStore.catalog) &&
      catalogStore.error !== dismissedCatalogError
  );
</script>

<div class="rs-shell">
  <Sidebar
    games={sidebarGames}
    selectedGameId={workspaceStore.selectedGameId}
    view={workspaceStore.view}
    {activeCount}
    {activePercent}
    version={updaterStore.currentVersion || '0.1.0'}
    onSelectGame={(gameId) => workspaceStore.selectGame(gameId)}
    onOpenSettings={handleOpenSettings}
  />

  <main class="rs-main">
    {#if modsStore.lastError}
      <div class="rs-banner rs-banner--danger" role="alert">
        <span class="rs-banner-text selectable">{modsStore.lastError.message}</span>
        <button
          type="button"
          class="rs-banner-dismiss"
          aria-label="Dismiss error"
          onclick={() => modsStore.clearError()}
        >
          <X size={14} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
    {/if}

    {#if workspaceStore.view !== 'settings' && settingsStore.error}
      <div class="rs-banner rs-banner--danger" role="alert">
        <span class="rs-banner-text selectable">{settingsStore.error.message}</span>
        <button
          type="button"
          class="rs-banner-dismiss"
          aria-label="Dismiss error"
          onclick={() => (settingsStore.error = null)}
        >
          <X size={14} strokeWidth={1.75} aria-hidden="true" />
        </button>
      </div>
    {/if}

    {#key workspaceStore.view === 'settings' ? 'settings' : `game:${workspaceStore.selectedGameId ?? ''}`}
      <div
        class="rs-view-frame"
        in:fly={{ y: reduced ? 0 : 8, duration: reduced ? 0 : 220, easing: quintOut }}
      >
        {#if workspaceStore.view === 'settings'}
          <SettingsView
            {games}
            {detectResults}
            {overrideVerified}
            onOpenFolder={handleOpenFolder}
            onPickGameFolder={handlePickGameFolder}
            onResetGameFolder={handleResetGameFolder}
            onRefreshCatalog={handleRefreshCatalog}
            onPickVaultRoot={handlePickVaultRoot}
            onClearOrphanCache={handleClearOrphanCache}
            onCheckUpdate={() => void updaterStore.check()}
            onApplyUpdate={() => void updaterStore.apply()}
          />
        {:else if !catalogStore.catalog && (initializing || catalogStore.loading)}
          <div class="rs-empty-state">
            <p class="rs-empty-copy text-body-secondary">Loading catalog…</p>
          </div>
        {:else if !catalogStore.catalog && catalogStore.source === 'none'}
          <div class="rs-empty-state">
            <span class="rs-empty-icon" aria-hidden="true">
              <WifiOff size={24} strokeWidth={1.75} />
            </span>
            <h1 class="rs-empty-title text-page-title">No catalog available</h1>
            <p class="rs-empty-copy text-body-secondary">
              {catalogStore.schemaError ||
                catalogStore.offlineError ||
                'Connect to the internet to fetch the Rainstaller mod catalog.'}
            </p>
            <Button variant="primary" size="md" onclick={handleRefreshCatalog}>
              <RefreshCw size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>Retry</span>
            </Button>
          </div>
        {:else if selectedGame}
          <GameHeader
            gameName={selectedGame.name}
            folderPath={currentFolderPath}
            folderVerified={currentFolderVerified}
            {updateCount}
            refreshing={catalogStore.loading}
            {updatingAll}
            onOpenFolder={() => handleOpenFolder(currentFolderPath)}
            onPickFolder={() => handlePickGameFolder(selectedGame.id)}
            onRefresh={handleRefreshCatalog}
            onUpdateAll={handleUpdateAll}
          />

          {#if catalogStore.source === 'cache'}
            <div class="rs-banner rs-banner--warning" role="status">
              <WifiOff size={14} strokeWidth={1.75} aria-hidden="true" />
              <span class="rs-banner-text">
                Showing cached catalog{#if catalogStore.offlineError}
                  — {catalogStore.offlineError}{/if}
              </span>
              <Button variant="ghost" size="sm" onclick={handleRefreshCatalog}>Retry</Button>
            </div>
          {/if}

          {#if showSchemaBanner}
            <div class="rs-banner rs-banner--danger" role="alert">
              <span class="rs-banner-text selectable">{catalogStore.schemaError}</span>
              <button
                type="button"
                class="rs-banner-dismiss"
                aria-label="Dismiss catalog error"
                onclick={() => (dismissedSchemaError = catalogStore.schemaError)}
              >
                <X size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>
            </div>
          {/if}

          {#if showCatalogErrorBanner}
            <div class="rs-banner rs-banner--danger" role="alert">
              <span class="rs-banner-text selectable">{catalogStore.error}</span>
              <button
                type="button"
                class="rs-banner-dismiss"
                aria-label="Dismiss catalog error"
                onclick={() => (dismissedCatalogError = catalogStore.error)}
              >
                <X size={14} strokeWidth={1.75} aria-hidden="true" />
              </button>
            </div>
          {/if}

          <ModToolbar
            bind:this={modToolbarRef}
            filter={workspaceStore.filter}
            allCount={currentMergedMods.length}
            {installedCount}
            {updateCount}
            searchQuery={workspaceStore.searchQuery}
            onFilterChange={(filter) => workspaceStore.setFilter(filter)}
            onSearchChange={(query) => workspaceStore.setSearchQuery(query)}
          />

          <div class="rs-mod-list scroll-stable">
            {#if filteredMods.length === 0}
              <div class="rs-empty-filter">
                <p class="rs-empty-copy text-body-secondary">
                  {hasActiveFilters
                    ? 'No mods match your current filter.'
                    : 'No mods listed for this game yet.'}
                </p>
                {#if hasActiveFilters}
                  <Button
                    variant="secondary"
                    size="sm"
                    onclick={() => {
                      workspaceStore.setFilter('all');
                      workspaceStore.setSearchQuery('');
                    }}
                  >
                    Clear filters
                  </Button>
                {/if}
              </div>
            {:else}
              <div class="rs-mod-grid">
                {#each filteredMods as item, idx (item.id)}
                  <div
                    class="rs-mod-grid-cell"
                    style="--card-delay: {Math.min(idx * 28, 220)}ms"
                    animate:flip={{
                      duration: reduced || filteredMods.length > 60 ? 0 : 280,
                      easing: quintOut
                    }}
                  >
                    <ModRow
                      {item}
                      selected={workspaceStore.drawerModId === item.id}
                      onSelect={(modId) => workspaceStore.openDrawer(modId)}
                      onInstall={(modId) => void modsStore.install(selectedGame.id, modId)}
                      onToggle={(modId, enabled) =>
                        void modsStore.toggle(selectedGame.id, modId, enabled)}
                      onUpdate={(modId) => void modsStore.update(selectedGame.id, modId)}
                      onRepair={(modId) => void modsStore.repair(selectedGame.id, modId)}
                      onCancel={(modId) => void modsStore.cancel(modId)}
                    />
                  </div>
                {/each}
              </div>
            {/if}
          </div>
        {:else}
          <div class="rs-empty-state">
            <h1 class="rs-empty-title text-page-title">No games in catalog</h1>
            <p class="rs-empty-copy text-body-secondary">
              The loaded catalog does not contain any games.
            </p>
            <Button variant="primary" size="md" onclick={handleRefreshCatalog}>
              <RefreshCw size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>Retry</span>
            </Button>
          </div>
        {/if}
      </div>
    {/key}
  </main>

  <ModDrawer
    item={drawerMod}
    allMods={currentMergedMods}
    verifyResult={drawerVerifyResult}
    onClose={() => workspaceStore.closeDrawer()}
    onSelectMod={(modId) => {
      if (currentMergedMods.some((m) => m.id === modId)) {
        workspaceStore.openDrawer(modId);
      }
    }}
    onInstall={(modId) => {
      if (selectedGame) void modsStore.install(selectedGame.id, modId);
    }}
    onToggle={(modId, enabled) => {
      if (selectedGame) void modsStore.toggle(selectedGame.id, modId, enabled);
    }}
    onUpdate={(modId) => {
      if (selectedGame) void modsStore.update(selectedGame.id, modId);
    }}
    onRepair={(modId) => {
      if (selectedGame) void modsStore.repair(selectedGame.id, modId);
    }}
    onCancel={(modId) => void modsStore.cancel(modId)}
    onVerify={(modId) => {
      if (selectedGame) void modsStore.verify(selectedGame.id, modId);
    }}
    onUninstall={(modId) => {
      if (selectedGame) void modsStore.requestUninstall(selectedGame.id, modId);
    }}
  />

  <ActionDialog
    dialog={modsStore.pendingDialog}
    allMods={currentMergedMods}
    onDismiss={() => modsStore.dismissDialog()}
    onConfirmCascadeDisable={(gameId, modId) =>
      void modsStore.confirmCascadeDisable(gameId, modId)}
    onConfirmCascadeUninstall={(gameId, modId, removeModifiedConfigs) =>
      void modsStore.confirmUninstall(gameId, modId, true, removeModifiedConfigs)}
    onConfirmEnableWithDeps={(gameId, modId) =>
      void modsStore.confirmEnableWithDeps(gameId, modId)}
    onConfirmUninstall={(gameId, modId, removeModifiedConfigs) =>
      void modsStore.confirmUninstall(gameId, modId, false, removeModifiedConfigs)}
    onConfirmFolderSwitch={(gameId, targetPath) =>
      void handleConfirmFolderSwitch(gameId, targetPath)}
  />
</div>

<style>
  .rs-shell {
    display: flex;
    width: 100%;
    height: 100%;
    padding: 16px;
    gap: 20px;
    overflow: hidden;
    background-color: var(--bg-canvas);
    background-image: var(--bg-canvas-mist);
    color: var(--text-primary);
  }

  .rs-main {
    display: flex;
    flex-direction: column;
    flex: 1;
    gap: 14px;
    min-width: 0;
    min-height: 0;
    background: transparent;
  }

  .rs-view-frame {
    display: flex;
    flex-direction: column;
    flex: 1;
    gap: 14px;
    min-width: 0;
    min-height: 0;
  }

  .rs-banner {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
    padding: 10px 14px;
    border: 1px solid var(--border);
    border-radius: 12px;
    backdrop-filter: blur(var(--glass-blur-sm));
    -webkit-backdrop-filter: blur(var(--glass-blur-sm));
    font-size: 12px;
    line-height: 16px;
  }

  .rs-banner--warning {
    background-color: var(--warning-soft);
    border-color: color-mix(in srgb, var(--warning) 28%, transparent);
    color: var(--warning);
  }

  .rs-banner--danger {
    background-color: var(--danger-soft);
    border-color: color-mix(in srgb, var(--danger) 28%, transparent);
    color: var(--danger);
  }

  .rs-banner-text {
    flex: 1;
    min-width: 0;
  }

  .rs-banner-dismiss {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    flex-shrink: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: inherit;
    cursor: pointer;
    opacity: 0.75;
    transition: opacity 120ms ease, background-color 120ms ease;
  }

  .rs-banner-dismiss:hover {
    opacity: 1;
    background-color: color-mix(in srgb, currentColor 10%, transparent);
  }

  .rs-mod-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px 8px 24px 4px;
    margin: -6px -4px 0 -4px;
  }

  .rs-mod-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: 16px;
    align-content: start;
  }

  .rs-mod-grid-cell {
    display: flex;
    min-width: 0;
    animation: rs-card-enter 320ms var(--ease-spring) var(--card-delay, 0ms) both;
  }

  .rs-mod-grid-cell > :global(.rs-mod-row) {
    width: 100%;
  }

  @keyframes rs-card-enter {
    from {
      opacity: 0;
      transform: translateY(10px) scale(0.985);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .rs-empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    flex: 1;
    padding: 32px;
    text-align: center;
  }

  .rs-empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 52px;
    height: 52px;
    border-radius: 14px;
    background-color: var(--bg-glass-card);
    backdrop-filter: blur(var(--glass-blur-sm));
    -webkit-backdrop-filter: blur(var(--glass-blur-sm));
    border: 1px solid var(--glass-rim);
    box-shadow: var(--shadow-glass-sm);
    color: var(--text-muted);
  }

  .rs-empty-title {
    margin: 0;
    color: var(--text-primary);
  }

  .rs-empty-copy {
    max-width: 400px;
    margin: 0;
    color: var(--text-secondary);
  }

  .rs-empty-filter {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 56px 24px;
    text-align: center;
  }
</style>
