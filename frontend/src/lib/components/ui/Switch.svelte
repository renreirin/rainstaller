<script lang="ts">
  import { Switch as BitsSwitch } from 'bits-ui';

  interface Props {
    checked: boolean;
    disabled?: boolean;
    busy?: boolean;
    ariaLabel: string;
    onCheckedChange: (value: boolean) => void;
  }

  let {
    checked,
    disabled = false,
    busy = false,
    ariaLabel,
    onCheckedChange
  }: Props = $props();

  const isDisabled = $derived(disabled || busy);
</script>

<BitsSwitch.Root
  {checked}
  disabled={isDisabled}
  aria-label={ariaLabel}
  aria-busy={busy ? 'true' : undefined}
  onCheckedChange={(value) => {
    if (!isDisabled) {
      onCheckedChange(value);
    }
  }}
  class="rs-switch {busy ? 'rs-switch--busy' : ''}"
>
  <BitsSwitch.Thumb class="rs-switch-thumb" />
</BitsSwitch.Root>

<style>
  :global(.rs-switch) {
    position: relative;
    display: inline-flex;
    align-items: center;
    width: 38px;
    height: 21px;
    flex-shrink: 0;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 9999px;
    background-color: var(--bg-inset);
    box-shadow: var(--neo-inset);
    cursor: pointer;
    transition:
      background-color 150ms cubic-bezier(0.2, 0.8, 0.2, 1),
      border-color 150ms ease,
      box-shadow 150ms ease,
      opacity 150ms ease;
  }

  :global(.rs-switch[data-state='checked']) {
    background-color: var(--brand);
    border-color: transparent;
    box-shadow:
      0 0 10px var(--brand-glow),
      inset 0 1px 0 rgba(255, 255, 255, 0.55);
  }

  :global(.rs-switch:hover:not(:disabled)) {
    border-color: var(--border-strong);
  }

  :global(.rs-switch[data-state='checked']:hover:not(:disabled)) {
    background-color: var(--brand-hover);
    border-color: transparent;
  }

  :global(.rs-switch:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(2px) scaleX(1.08);
  }

  :global(.rs-switch[data-state='checked']:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(19px) scaleX(1.08);
  }

  :global(.rs-switch:disabled) {
    cursor: not-allowed;
    opacity: 0.52;
  }

  :global(.rs-switch--busy) {
    animation: rs-switch-pulse 1.1s ease-in-out infinite;
  }

  :global(.rs-switch-thumb) {
    display: block;
    width: 15px;
    height: 15px;
    border-radius: 9999px;
    background-color: var(--switch-thumb-off);
    box-shadow:
      1px 1px 3px rgba(3, 6, 8, 0.65),
      inset 0 1px 0 rgba(255, 255, 255, 0.35);
    transform: translateX(2px);
    transform-origin: left center;
    transition:
      transform 150ms cubic-bezier(0.2, 0.8, 0.2, 1),
      background-color 150ms ease,
      box-shadow 150ms ease;
  }

  :global(.rs-switch[data-state='checked'] .rs-switch-thumb) {
    background-color: var(--switch-thumb-on);
    box-shadow: 0 1px 2px rgba(4, 10, 12, 0.45);
    transform: translateX(19px);
    transform-origin: right center;
  }

  @keyframes rs-switch-pulse {
    0%,
    100% {
      opacity: 0.68;
    }
    50% {
      opacity: 0.42;
    }
  }
</style>
