<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';

  type Variant = 'primary' | 'secondary' | 'ghost' | 'danger';
  type Size = 'sm' | 'md';

  interface Props extends HTMLButtonAttributes {
    variant?: Variant;
    size?: Size;
    disabled?: boolean;
    children: Snippet;
  }

  let {
    variant = 'secondary',
    size = 'md',
    type = 'button',
    disabled = false,
    onclick,
    class: className = '',
    children,
    ...rest
  }: Props = $props();
</script>

<button
  {type}
  {disabled}
  data-variant={variant}
  data-size={size}
  class="rs-btn rs-btn--{variant} rs-btn--{size} {className}"
  onclick={(event) => {
    if (!disabled) {
      onclick?.(event);
    }
  }}
  {...rest}
>
  {@render children()}
</button>

<style>
  .rs-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border: 1px solid transparent;
    border-radius: 8px;
    font-family: var(--font-sans);
    font-weight: 500;
    letter-spacing: -0.005em;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      border-color 120ms ease,
      box-shadow 120ms ease,
      color 120ms ease,
      transform 100ms ease,
      opacity 120ms ease;
  }

  .rs-btn:active:not(:disabled) {
    transform: translateY(0.5px);
  }

  .rs-btn:disabled {
    cursor: not-allowed;
    opacity: 0.48;
    box-shadow: none;
  }

  .rs-btn--sm {
    height: 30px;
    padding: 0 12px;
    font-size: 12px;
    line-height: 16px;
    border-radius: 9px;
  }

  .rs-btn--md {
    height: 36px;
    padding: 0 16px;
    font-size: 13px;
    line-height: 18px;
    border-radius: 10px;
  }

  .rs-btn--primary {
    background-color: var(--brand);
    color: var(--brand-foreground);
    font-weight: 600;
    box-shadow:
      0 2px 8px rgba(4, 8, 10, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.65);
  }

  .rs-btn--primary:hover:not(:disabled) {
    background-color: var(--brand-hover);
    box-shadow:
      0 0 12px var(--brand-glow),
      0 3px 10px rgba(4, 8, 10, 0.5),
      inset 0 1px 0 rgba(255, 255, 255, 0.75);
  }

  .rs-btn--primary:active:not(:disabled) {
    box-shadow: 0 1px 3px rgba(4, 8, 10, 0.55);
  }

  .rs-btn--secondary {
    background-color: var(--bg-surface);
    border-color: var(--border);
    box-shadow: var(--neo-raised-sm);
    color: var(--text-primary);
  }

  .rs-btn--secondary:hover:not(:disabled) {
    background-color: var(--bg-surface-hover);
    border-color: var(--border-strong);
  }

  .rs-btn--secondary:active:not(:disabled) {
    background-color: var(--bg-inset);
    box-shadow: var(--neo-pressed);
  }

  .rs-btn--ghost {
    background-color: transparent;
    color: var(--text-secondary);
  }

  .rs-btn--ghost:hover:not(:disabled) {
    background-color: var(--bg-surface);
    border-color: var(--border);
    color: var(--text-primary);
  }

  .rs-btn--ghost:active:not(:disabled) {
    background-color: var(--bg-inset);
    box-shadow: var(--neo-pressed);
  }

  .rs-btn--danger {
    background-color: var(--danger);
    color: var(--danger-foreground);
    font-weight: 600;
    box-shadow:
      0 2px 8px rgba(4, 8, 10, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.28);
  }

  .rs-btn--danger:hover:not(:disabled) {
    filter: brightness(1.06);
  }

  .rs-btn--danger:active:not(:disabled) {
    filter: brightness(0.96);
    box-shadow: 0 1px 3px rgba(4, 8, 10, 0.55);
  }
</style>
