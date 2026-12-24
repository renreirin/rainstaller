<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLAttributes } from 'svelte/elements';

  type Tone = 'neutral' | 'brand' | 'success' | 'warning' | 'danger';

  interface Props extends HTMLAttributes<HTMLSpanElement> {
    tone?: Tone;
    children: Snippet;
  }

  let { tone = 'neutral', class: className = '', children, ...rest }: Props = $props();
</script>

<span data-tone={tone} class="rs-badge rs-badge--{tone} {className}" {...rest}>
  {@render children()}
</span>

<style>
  .rs-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 20px;
    padding: 0 8px;
    border: 1px solid transparent;
    border-radius: 9999px;
    font-family: var(--font-sans);
    font-size: 11px;
    line-height: 16px;
    font-weight: 500;
    white-space: nowrap;
  }

  .rs-badge--neutral {
    background-color: var(--bg-glass-subtle);
    color: var(--text-secondary);
    border-color: var(--border);
  }

  .rs-badge--brand {
    background-color: var(--brand-soft);
    color: var(--brand);
    border-color: color-mix(in srgb, var(--brand) 22%, transparent);
  }

  .rs-badge--success {
    background-color: var(--success-soft);
    color: var(--success);
    border-color: color-mix(in srgb, var(--success) 24%, transparent);
  }

  .rs-badge--warning {
    background-color: var(--warning-soft);
    color: var(--warning);
    border-color: color-mix(in srgb, var(--warning) 24%, transparent);
  }

  .rs-badge--danger {
    background-color: var(--danger-soft);
    color: var(--danger);
    border-color: color-mix(in srgb, var(--danger) 24%, transparent);
  }
</style>
