<script lang="ts">
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import Input from './ui/Input.svelte';
  import type { ModFilter } from '../stores/workspace.svelte';

  interface Props {
    filter: ModFilter;
    allCount: number;
    installedCount: number;
    updateCount: number;
    searchQuery: string;
    onFilterChange: (filter: ModFilter) => void;
    onSearchChange: (query: string) => void;
  }

  let {
    filter,
    allCount,
    installedCount,
    updateCount,
    searchQuery,
    onFilterChange,
    onSearchChange
  }: Props = $props();

  let inputEl = $state<HTMLInputElement | undefined>(undefined);

  const options = $derived<
    Array<{ id: ModFilter; label: string; count: number; active: boolean }>
  >([
    { id: 'all', label: 'All', count: allCount, active: filter === 'all' },
    { id: 'installed', label: 'Installed', count: installedCount, active: filter === 'installed' },
    { id: 'updates', label: 'Updates', count: updateCount, active: filter === 'updates' }
  ]);

  export function focusSearch(): void {
    inputEl?.focus();
    inputEl?.select();
  }

  function clearSearch(): void {
    onSearchChange('');
    inputEl?.focus();
  }
</script>

<div class="rs-toolbar">
  <div class="rs-segmented" role="group" aria-label="Filter mods">
    {#each options as option (option.id)}
      <button
        type="button"
        class="rs-segment {option.active ? 'rs-segment--active' : ''}"
        aria-pressed={option.active}
        onclick={() => onFilterChange(option.id)}
      >
        <span>{option.label}</span>
        <span class="rs-segment-count text-meta-mono tabular-nums">{option.count}</span>
      </button>
    {/each}
  </div>

  <div class="rs-search-wrap">
    <Search size={14} strokeWidth={1.75} class="rs-search-icon" aria-hidden="true" />
    <Input
      bind:inputEl
      value={searchQuery}
      placeholder="Search mods..."
      aria-label="Search mods"
      class="rs-toolbar-search-input"
      oninput={(event) => onSearchChange(event.currentTarget.value)}
    />
    {#if searchQuery.length > 0}
      <button
        type="button"
        class="rs-search-clear"
        aria-label="Clear search"
        onclick={clearSearch}
      >
        <X size={13} strokeWidth={1.75} aria-hidden="true" />
      </button>
    {:else}
      <kbd class="rs-search-kbd" aria-hidden="true">/</kbd>
    {/if}
  </div>
</div>

<style>
  .rs-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-shrink: 0;
    padding: 10px 16px;
    background-color: transparent;
    border-bottom: 1px solid var(--border);
  }

  .rs-segmented {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background-color: var(--bg-inset);
    box-shadow: var(--neo-inset);
    flex-shrink: 0;
  }

  .rs-segment {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: 7px;
    background-color: transparent;
    color: var(--text-secondary);
    font-family: var(--font-sans);
    font-size: 13px;
    line-height: 18px;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      border-color 120ms ease,
      box-shadow 120ms ease,
      color 120ms ease;
  }

  .rs-segment:hover:not(.rs-segment--active) {
    color: var(--text-primary);
  }

  .rs-segment--active {
    background-color: var(--bg-surface);
    border-color: var(--border-strong);
    box-shadow: var(--neo-raised-sm);
    color: var(--brand);
  }

  .rs-segment-count {
    font-size: 11px;
    line-height: 16px;
    color: var(--text-muted);
  }

  .rs-segment--active .rs-segment-count {
    color: var(--brand);
  }

  .rs-search-wrap {
    position: relative;
    display: flex;
    align-items: center;
    width: 240px;
    min-width: 150px;
    flex-shrink: 1;
  }

  .rs-search-wrap :global(.rs-search-icon) {
    position: absolute;
    left: 10px;
    color: var(--text-muted);
    pointer-events: none;
  }

  .rs-search-wrap :global(.rs-toolbar-search-input) {
    padding-left: 30px;
    padding-right: 30px;
  }

  .rs-search-kbd {
    position: absolute;
    right: 8px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--border);
    border-radius: 4px;
    background-color: var(--bg-surface);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
    line-height: 14px;
    pointer-events: none;
  }

  .rs-search-clear {
    position: absolute;
    right: 6px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  .rs-search-clear:hover {
    background-color: color-mix(in srgb, var(--text-primary) 7%, transparent);
    color: var(--text-primary);
  }
</style>
