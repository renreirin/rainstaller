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
    width: 36px;
    height: 20px;
    flex-shrink: 0;
    padding: 0;
    border: 0;
    border-radius: 9999px;
    background-color: var(--border-strong);
    cursor: pointer;
    transition: background-color 150ms cubic-bezier(0.2, 0.8, 0.2, 1), opacity 150ms ease;
  }

  :global(.rs-switch[data-state='checked']) {
    background-color: var(--brand);
  }

  :global(.rs-switch:hover:not(:disabled)) {
    filter: brightness(0.96);
  }

  :global(.rs-switch[data-state='checked']:hover:not(:disabled)) {
    background-color: var(--brand-hover);
    filter: none;
  }

  :global(.rs-switch:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(2px) scaleX(1.08);
  }

  :global(.rs-switch[data-state='checked']:active:not(:disabled) .rs-switch-thumb) {
    transform: translateX(18px) scaleX(1.08);
  }

  :global(.rs-switch:disabled) {
    cursor: not-allowed;
    opacity: 0.55;
  }

  :global(.rs-switch--busy) {
    animation: rs-switch-pulse 1.1s ease-in-out infinite;
  }

  :global(.rs-switch-thumb) {
    display: block;
    width: 16px;
    height: 16px;
    border-radius: 9999px;
    background-color: var(--switch-thumb);
    box-shadow: 0 1px 2px rgba(13, 31, 34, 0.16);
    transform: translateX(2px);
    transform-origin: left center;
    transition: transform 150ms cubic-bezier(0.2, 0.8, 0.2, 1);
  }

  :global(.rs-switch[data-state='checked'] .rs-switch-thumb) {
    transform: translateX(18px);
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
