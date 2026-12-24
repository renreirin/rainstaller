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
    border-radius: 10px;
    font-family: var(--font-sans);
    font-weight: 500;
    letter-spacing: -0.005em;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color 180ms var(--ease-fluid),
      border-color 180ms var(--ease-fluid),
      box-shadow 220ms var(--ease-fluid),
      color 180ms var(--ease-fluid),
      transform 200ms var(--ease-spring),
      opacity 180ms var(--ease-fluid);
  }

  .rs-btn:active:not(:disabled) {
    transform: scale(0.97);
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
      0 6px 18px -6px rgba(2, 6, 8, 0.5),
      inset 0 1px 0 rgba(255, 255, 255, 0.65);
  }

  .rs-btn--primary:hover:not(:disabled) {
    background-color: var(--brand-hover);
    transform: translateY(-1px);
    box-shadow:
      0 0 18px var(--brand-glow),
      0 8px 22px -6px rgba(2, 6, 8, 0.56),
      inset 0 1px 0 rgba(255, 255, 255, 0.78);
  }

  .rs-btn--primary:active:not(:disabled) {
    transform: scale(0.97);
    box-shadow: 0 2px 8px rgba(2, 6, 8, 0.5);
  }

  .rs-btn--secondary {
    background-color: var(--bg-glass-control);
    backdrop-filter: blur(var(--glass-blur-sm));
    -webkit-backdrop-filter: blur(var(--glass-blur-sm));
    border-color: var(--border);
    box-shadow: var(--shadow-glass-sm);
    color: var(--text-primary);
  }

  .rs-btn--secondary:hover:not(:disabled) {
    background-color: var(--bg-glass-control-hover);
    border-color: var(--border-strong);
    transform: translateY(-1px);
  }

  .rs-btn--secondary:active:not(:disabled) {
    background-color: var(--bg-glass-subtle);
    transform: scale(0.97);
  }

  .rs-btn--ghost {
    background-color: transparent;
    color: var(--text-secondary);
  }

  .rs-btn--ghost:hover:not(:disabled) {
    background-color: var(--bg-glass-control);
    border-color: var(--border);
    color: var(--text-primary);
  }

  .rs-btn--ghost:active:not(:disabled) {
    background-color: var(--bg-glass-subtle);
    transform: scale(0.97);
  }

  .rs-btn--danger {
    background-color: var(--danger);
    color: var(--danger-foreground);
    font-weight: 600;
    box-shadow:
      0 6px 18px -6px rgba(2, 6, 8, 0.5),
      inset 0 1px 0 rgba(255, 255, 255, 0.28);
  }

  .rs-btn--danger:hover:not(:disabled) {
    filter: brightness(1.06);
    transform: translateY(-1px);
  }

  .rs-btn--danger:active:not(:disabled) {
    filter: brightness(0.96);
    transform: scale(0.97);
  }
</style>
