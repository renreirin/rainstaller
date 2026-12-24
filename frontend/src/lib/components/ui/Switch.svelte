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
    width: 44px;
    height: 24px;
    flex-shrink: 0;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 9999px;
    background-color: var(--bg-glass-subtle);
    box-shadow: inset 0 1px 0 rgba(230, 255, 252, 0.06);
    cursor: pointer;
    transition:
      background-color 240ms var(--ease-fluid),
      border-color 220ms var(--ease-fluid),
      box-shadow 260ms var(--ease-fluid),
      opacity 180ms var(--ease-fluid);
  }

  :global(.rs-switch[data-state='checked']) {
    background-color: var(--brand);
    border-color: transparent;
    box-shadow:
      0 0 16px var(--brand-glow),
      inset 0 1px 0 rgba(255, 255, 255, 0.65);
  }

  :global(.rs-switch:hover:not(:disabled)) {
    border-color: var(--border-strong);
    background-color: var(--bg-glass-control);
  }

  :global(.rs-switch[data-state='checked']:hover:not(:disabled)) {
    background-color: var(--brand-hover);
    border-color: transparent;
  }

  :global(.rs-switch:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(2px) scaleX(1.14) scaleY(0.94);
  }

  :global(.rs-switch[data-state='checked']:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(22px) scaleX(1.14) scaleY(0.94);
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
    width: 18px;
    height: 18px;
    border-radius: 9999px;
    background-color: var(--switch-thumb-off);
    box-shadow:
      0 2px 6px rgba(2, 6, 8, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.45);
    transform: translateX(2px);
    transform-origin: left center;
    transition:
      transform 260ms var(--ease-spring),
      background-color 220ms var(--ease-fluid),
      box-shadow 220ms var(--ease-fluid);
  }

  :global(.rs-switch[data-state='checked'] .rs-switch-thumb) {
    background-color: var(--switch-thumb-on);
    box-shadow: 0 2px 6px rgba(4, 10, 12, 0.4);
    transform: translateX(22px);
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
