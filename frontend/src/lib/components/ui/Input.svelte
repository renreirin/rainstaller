<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLInputAttributes, 'value'> {
    value?: string;
    placeholder?: string;
    inputEl?: HTMLInputElement;
  }

  let {
    value = $bindable(''),
    placeholder,
    inputEl = $bindable(),
    type = 'text',
    class: className = '',
    ...rest
  }: Props = $props();
</script>

<input
  bind:this={inputEl}
  bind:value
  {type}
  {placeholder}
  class="rs-input {className}"
  {...rest}
/>

<style>
  .rs-input {
    width: 100%;
    height: 36px;
    padding: 0 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background-color: var(--bg-glass-subtle);
    backdrop-filter: blur(var(--glass-blur-sm));
    -webkit-backdrop-filter: blur(var(--glass-blur-sm));
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: 13px;
    line-height: 18px;
    transition:
      border-color 180ms var(--ease-fluid),
      background-color 180ms var(--ease-fluid),
      box-shadow 180ms var(--ease-fluid);
  }

  .rs-input::placeholder {
    color: var(--text-muted);
  }

  .rs-input:hover:not(:disabled) {
    border-color: var(--border-strong);
    background-color: var(--bg-glass-control);
  }

  .rs-input:focus-visible {
    outline: 2px solid var(--brand);
    outline-offset: 0;
    background-color: var(--bg-glass-control);
    border-color: var(--brand);
  }

  .rs-input:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
</style>
