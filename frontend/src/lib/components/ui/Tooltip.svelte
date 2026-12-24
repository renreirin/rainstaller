<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Tooltip as BitsTooltip } from 'bits-ui';

  interface Props {
    text: string;
    children: Snippet;
    side?: 'top' | 'right' | 'bottom' | 'left';
    sideOffset?: number;
  }

  let { text, children, side = 'top', sideOffset = 6 }: Props = $props();

  function triggerProps(props: Record<string, unknown>): Record<string, unknown> {
    const { type: _type, ...rest } = props;
    return rest;
  }
</script>

<BitsTooltip.Provider delayDuration={300}>
  <BitsTooltip.Root>
    <BitsTooltip.Trigger tabindex={-1}>
      {#snippet child({ props })}
        <span
          {...triggerProps(props)}
          class="rs-tooltip-trigger"
          onfocusin={props.onfocus as ((e: FocusEvent) => void) | undefined}
          onfocusout={props.onblur as ((e: FocusEvent) => void) | undefined}
        >
          {@render children()}
        </span>
      {/snippet}
    </BitsTooltip.Trigger>
    <BitsTooltip.Portal>
      <BitsTooltip.Content role="tooltip" {side} {sideOffset} class="rs-tooltip-content">
        {text}
      </BitsTooltip.Content>
    </BitsTooltip.Portal>
  </BitsTooltip.Root>
</BitsTooltip.Provider>

<style>
  .rs-tooltip-trigger {
    display: inline-flex;
  }

  :global(.rs-tooltip-content) {
    z-index: 60;
    padding: 5px 9px;
    border: 1px solid var(--glass-rim);
    border-radius: 8px;
    background-color: var(--bg-glass-elevated);
    backdrop-filter: blur(var(--glass-blur)) saturate(140%);
    -webkit-backdrop-filter: blur(var(--glass-blur)) saturate(140%);
    box-shadow: var(--shadow-tooltip);
    color: var(--text-primary);
    font-family: var(--font-sans);
    font-size: 12px;
    line-height: 16px;
    font-weight: 500;
    pointer-events: none;
  }
</style>
