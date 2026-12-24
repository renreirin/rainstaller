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
    transition: background-color 120ms ease, border-color 120ms ease, color 120ms ease,
      transform 80ms ease, opacity 120ms ease;
  }

  .rs-btn:active:not(:disabled) {
    transform: translateY(0.5px);
  }

  .rs-btn:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }

  .rs-btn--sm {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
    line-height: 16px;
    border-radius: 6px;
  }

  .rs-btn--md {
    height: 34px;
    padding: 0 14px;
    font-size: 13px;
    line-height: 18px;
  }

  .rs-btn--primary {
    background-color: var(--brand);
    color: var(--brand-foreground);
  }

  .rs-btn--primary:hover:not(:disabled) {
    background-color: var(--brand-hover);
  }

  .rs-btn--secondary {
    background-color: var(--bg-canvas);
    border-color: var(--border-strong);
    color: var(--text-primary);
  }

  .rs-btn--secondary:hover:not(:disabled) {
    background-color: var(--bg-subtle);
  }

  .rs-btn--ghost {
    background-color: transparent;
    color: var(--text-secondary);
  }

  .rs-btn--ghost:hover:not(:disabled) {
    background-color: var(--bg-subtle);
    color: var(--text-primary);
  }

  .rs-btn--danger {
    background-color: var(--danger);
    color: #ffffff;
  }

  .rs-btn--danger:hover:not(:disabled) {
    filter: brightness(0.92);
  }

  :global([data-theme='dark']) .rs-btn--danger {
    color: #2b060c;
  }
</style>
