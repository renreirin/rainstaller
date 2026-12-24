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
    background-color: var(--bg-inset);
    box-shadow: var(--neo-inset);
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: 13px;
    line-height: 18px;
    transition: border-color 120ms ease, background-color 120ms ease, box-shadow 120ms ease;
  }

  .rs-input::placeholder {
    color: var(--text-muted);
  }

  .rs-input:hover:not(:disabled) {
    border-color: var(--border-strong);
  }

  .rs-input:focus-visible {
    outline: 2px solid var(--brand);
    outline-offset: 0;
    background-color: var(--bg-inset);
    border-color: var(--brand);
  }

  .rs-input:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
</style>
