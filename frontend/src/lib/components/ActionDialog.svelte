<script lang="ts">
  import Dialog from './ui/Dialog.svelte';
  import Button from './ui/Button.svelte';
  import type { MergedModItem, PendingDialog } from '../types/models';

  interface Props {
    dialog: PendingDialog | null;
    allMods?: MergedModItem[];
    onDismiss: () => void;
    onConfirmCascadeDisable: (gameId: string, modId: string) => void;
    onConfirmCascadeUninstall: (
      gameId: string,
      modId: string,
      removeModifiedConfigs: boolean
    ) => void;
    onConfirmEnableWithDeps: (gameId: string, modId: string) => void;
    onConfirmUninstall: (
      gameId: string,
      modId: string,
      removeModifiedConfigs: boolean
    ) => void;
    onConfirmFolderSwitch: (gameId: string, targetPath: string | null) => void;
  }

  let {
    dialog,
    allMods = [],
    onDismiss,
    onConfirmCascadeDisable,
    onConfirmCascadeUninstall,
    onConfirmEnableWithDeps,
    onConfirmUninstall,
    onConfirmFolderSwitch
  }: Props = $props();

  let displayDialog = $state<PendingDialog | null>(null);
  let removeModifiedConfigs = $state(false);

  $effect(() => {
    if (dialog) {
      displayDialog = dialog;
      removeModifiedConfigs =
        dialog.kind === 'uninstallConfirm' ? dialog.removeModifiedConfigs : false;
    }
  });

  function modLabel(id: string): string {
    return allMods.find((m) => m.id === id)?.name ?? id;
  }

  function handleCascadeDisable(): void {
    if (displayDialog?.kind === 'dependentDisable') {
      onConfirmCascadeDisable(displayDialog.gameId, displayDialog.modId);
    }
  }

  function handleCascadeUninstall(): void {
    if (displayDialog?.kind === 'dependentUninstall') {
      onConfirmCascadeUninstall(
        displayDialog.gameId,
        displayDialog.modId,
        displayDialog.removeModifiedConfigs
      );
    }
  }

  function handleEnableWithDeps(): void {
    if (displayDialog?.kind === 'missingDepsEnable') {
      onConfirmEnableWithDeps(displayDialog.gameId, displayDialog.modId);
    }
  }

  function handleUninstall(): void {
    if (displayDialog?.kind === 'uninstallConfirm') {
      onConfirmUninstall(displayDialog.gameId, displayDialog.modId, removeModifiedConfigs);
    }
  }

  function handleFolderSwitch(): void {
    if (displayDialog?.kind === 'folderSwitch') {
      onConfirmFolderSwitch(displayDialog.gameId, displayDialog.targetPath);
    }
  }

  const title = $derived.by(() => {
    if (!displayDialog) return '';
    switch (displayDialog.kind) {
      case 'dependentDisable':
        return `Disable ${displayDialog.modName} and dependents?`;
      case 'dependentUninstall':
        return `Uninstall ${displayDialog.modName} and dependents?`;
      case 'missingDepsEnable':
        return 'Enable required dependencies?';
      case 'conflict':
        return 'File conflict detected';
      case 'uninstallConfirm':
        return `Uninstall ${displayDialog.modName}?`;
      case 'folderSwitch':
        return 'Enabled mods in current folder';
      case 'unmanagedNotice':
        return 'Existing files detected';
    }
  });

  const description = $derived.by(() => {
    if (!displayDialog) return undefined;
    switch (displayDialog.kind) {
      case 'dependentDisable':
        return `Other active mods depend on ${displayDialog.modName}.`;
      case 'dependentUninstall':
        return `Other active mods depend on ${displayDialog.modName}.`;
      case 'missingDepsEnable':
        return `${displayDialog.modName} requires additional mods before it can be enabled.`;
      case 'conflict':
        return 'Rainstaller refused to overwrite a file owned by another enabled mod.';
      case 'uninstallConfirm':
        return 'Deployed files will be removed and original backups restored.';
      case 'folderSwitch':
        return 'Disable active mods before changing this game folder.';
      case 'unmanagedNotice':
        return 'Some unmanaged files were already present before installation.';
    }
  });
</script>

<Dialog
  open={dialog !== null}
  {title}
  {description}
  onOpenChange={(open) => {
    if (!open) onDismiss();
  }}
>
  {#if displayDialog?.kind === 'dependentDisable'}
    <div class="rs-dialog-stack">
      <p class="rs-dialog-copy">{displayDialog.message}</p>
      <ul class="rs-item-list">
        {#each displayDialog.dependents as depId (depId)}
          <li class="rs-item-row">{modLabel(depId)}</li>
        {/each}
      </ul>
    </div>
  {:else if displayDialog?.kind === 'dependentUninstall'}
    <div class="rs-dialog-stack">
      <p class="rs-dialog-copy">{displayDialog.message}</p>
      <ul class="rs-item-list">
        {#each displayDialog.dependents as depId (depId)}
          <li class="rs-item-row">{modLabel(depId)}</li>
        {/each}
      </ul>
      {#if displayDialog.removeModifiedConfigs}
        <p class="rs-dialog-note">Modified config files will also be deleted.</p>
      {/if}
    </div>
  {:else if displayDialog?.kind === 'missingDepsEnable'}
    <div class="rs-dialog-stack">
      <p class="rs-dialog-copy">{displayDialog.message}</p>

      {#if displayDialog.disabledDeps.length > 0}
        <div class="rs-group">
          <div class="rs-group-label text-section-label">Disabled (will be enabled)</div>
          <ul class="rs-item-list">
            {#each displayDialog.disabledDeps as depId (depId)}
              <li class="rs-item-row">{modLabel(depId)}</li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if displayDialog.notInstalledDeps.length > 0}
        <div class="rs-group">
          <div class="rs-group-label text-section-label">Not installed</div>
          <ul class="rs-item-list">
            {#each displayDialog.notInstalledDeps as depId (depId)}
              <li class="rs-item-row">{modLabel(depId)}</li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if displayDialog.disabledDeps.length === 0 && displayDialog.notInstalledDeps.length === 0 && displayDialog.missingDeps.length > 0}
        <ul class="rs-item-list">
          {#each displayDialog.missingDeps as depId (depId)}
            <li class="rs-item-row">{modLabel(depId)}</li>
          {/each}
        </ul>
      {/if}
    </div>
  {:else if displayDialog?.kind === 'conflict'}
    <div class="rs-dialog-stack">
      {#if displayDialog.message}
        <p class="rs-dialog-copy">{displayDialog.message}</p>
      {/if}
      <div class="rs-detail-card">
        <div class="rs-detail-row">
          <span class="rs-detail-label">Conflicting file</span>
          <span class="rs-detail-value text-meta-mono selectable">
            {displayDialog.path || 'Unknown path'}
          </span>
        </div>
        <div class="rs-detail-row">
          <span class="rs-detail-label">Owned by</span>
          <span class="rs-detail-value rs-owner-name">
            {modLabel(displayDialog.conflictModId)}
          </span>
        </div>
      </div>
    </div>
  {:else if displayDialog?.kind === 'uninstallConfirm'}
    <div class="rs-dialog-stack">
      <p class="rs-dialog-copy">
        All managed files for {displayDialog.modName} will be removed from the game folder,
        original backed-up files will be restored, and modified config files will be kept unless
        you select the option below.
      </p>

      {#if displayDialog.hasModifiedConfigs}
        <label class="rs-checkbox-row">
          <input type="checkbox" bind:checked={removeModifiedConfigs} />
          <span>Also delete modified config files</span>
        </label>
        <ul class="rs-item-list">
          {#each displayDialog.modifiedConfigs as cfgPath (cfgPath)}
            <li class="rs-item-row text-meta-mono selectable">{cfgPath}</li>
          {/each}
        </ul>
      {/if}
    </div>
  {:else if displayDialog?.kind === 'folderSwitch'}
    <div class="rs-dialog-stack">
      <p class="rs-dialog-copy">{displayDialog.message}</p>
      <div class="rs-detail-card">
        {#if displayDialog.deployedRoot}
          <div class="rs-detail-row">
            <span class="rs-detail-label">Current folder</span>
            <span class="rs-detail-value text-meta-mono selectable">
              {displayDialog.deployedRoot}
            </span>
          </div>
        {/if}
        <div class="rs-detail-row">
          <span class="rs-detail-label">Target folder</span>
          <span class="rs-detail-value text-meta-mono selectable">
            {displayDialog.targetPath ?? 'Auto-detected Steam folder'}
          </span>
        </div>
      </div>
    </div>
  {:else if displayDialog?.kind === 'unmanagedNotice'}
    <div class="rs-dialog-stack">
      <ul class="rs-item-list">
        {#each displayDialog.notices as notice, idx (idx)}
          <li class="rs-item-row text-meta-mono selectable">{notice}</li>
        {/each}
      </ul>
    </div>
  {/if}

  {#snippet footer()}
    {#if displayDialog?.kind === 'dependentDisable'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>Cancel</Button>
      <Button variant="danger" size="sm" onclick={handleCascadeDisable}>
        Disable all {displayDialog.dependents.length + 1}
      </Button>
    {:else if displayDialog?.kind === 'dependentUninstall'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>Cancel</Button>
      <Button variant="danger" size="sm" onclick={handleCascadeUninstall}>
        Uninstall all {displayDialog.dependents.length + 1}
      </Button>
    {:else if displayDialog?.kind === 'missingDepsEnable'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>
        {displayDialog.notInstalledDeps.length > 0 ? 'Close' : 'Cancel'}
      </Button>
      {#if displayDialog.notInstalledDeps.length === 0}
        <Button variant="primary" size="sm" onclick={handleEnableWithDeps}>
          Enable all
        </Button>
      {/if}
    {:else if displayDialog?.kind === 'conflict'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>Close</Button>
    {:else if displayDialog?.kind === 'uninstallConfirm'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>Cancel</Button>
      <Button variant="danger" size="sm" onclick={handleUninstall}>
        Uninstall
      </Button>
    {:else if displayDialog?.kind === 'folderSwitch'}
      <Button variant="secondary" size="sm" onclick={onDismiss}>Cancel</Button>
      <Button variant="primary" size="sm" onclick={handleFolderSwitch}>
        Disable mods & switch folder
      </Button>
    {:else if displayDialog?.kind === 'unmanagedNotice'}
      <Button variant="primary" size="sm" onclick={onDismiss}>Got it</Button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .rs-dialog-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .rs-dialog-copy {
    margin: 0;
    color: var(--text-secondary);
  }

  .rs-dialog-note {
    margin: 0;
    font-size: 12px;
    color: var(--warning);
  }

  .rs-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rs-group-label {
    color: var(--text-muted);
  }

  .rs-item-list {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-inset);
    box-shadow: var(--neo-inset);
    overflow: hidden;
  }

  .rs-item-row {
    padding: 7px 10px;
    border-bottom: 1px solid var(--border);
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .rs-item-row:last-child {
    border-bottom: 0;
  }

  .rs-detail-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg-inset);
    box-shadow: var(--neo-inset);
  }

  .rs-detail-row {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .rs-detail-label {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .rs-detail-value {
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  .rs-owner-name {
    font-weight: 500;
  }

  .rs-checkbox-row {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--text-primary);
    cursor: pointer;
  }

  .rs-checkbox-row input {
    width: 15px;
    height: 15px;
    accent-color: var(--brand);
    cursor: pointer;
  }
</style>
