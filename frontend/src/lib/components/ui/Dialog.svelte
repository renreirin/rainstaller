<script lang="ts">
  import type { Snippet } from 'svelte';
  import { Dialog as BitsDialog } from 'bits-ui';
  import { fade, scale } from 'svelte/transition';
  import { backOut, quintOut } from 'svelte/easing';
  import X from '@lucide/svelte/icons/x';

  interface Props {
    open: boolean;
    title: string;
    description?: string;
    onOpenChange: (value: boolean) => void;
    children: Snippet;
    footer?: Snippet;
  }

  let { open, title, description, onOpenChange, children, footer }: Props = $props();

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }
</script>

<BitsDialog.Root {open} {onOpenChange}>
  <BitsDialog.Portal>
    <BitsDialog.Overlay forceMount>
      {#snippet child({ props, open: isOpen })}
        {#if isOpen}
          <div
            {...props}
            class="rs-dialog-overlay"
            transition:fade={{ duration: prefersReducedMotion() ? 60 : 200 }}
          ></div>
        {/if}
      {/snippet}
    </BitsDialog.Overlay>

    <BitsDialog.Content forceMount>
      {#snippet child({ props, open: isOpen })}
        {#if isOpen}
          <div
            {...props}
            class="rs-dialog-content"
            in:scale={{
              start: prefersReducedMotion() ? 1 : 0.94,
              duration: prefersReducedMotion() ? 60 : 260,
              easing: backOut
            }}
            out:scale={{
              start: prefersReducedMotion() ? 1 : 0.96,
              duration: prefersReducedMotion() ? 60 : 160,
              easing: quintOut
            }}
          >
            <div class="rs-dialog-header">
              <div class="min-w-0 flex-1">
                <BitsDialog.Title class="rs-dialog-title">{title}</BitsDialog.Title>
                {#if description}
                  <BitsDialog.Description class="rs-dialog-description">
                    {description}
                  </BitsDialog.Description>
                {/if}
              </div>
              <BitsDialog.Close class="rs-dialog-close" aria-label="Close">
                <X size={16} strokeWidth={1.75} />
              </BitsDialog.Close>
            </div>

            <div class="rs-dialog-body selectable">
              {@render children()}
            </div>

            {#if footer}
              <div class="rs-dialog-footer">
                {@render footer()}
              </div>
            {/if}
          </div>
        {/if}
      {/snippet}
    </BitsDialog.Content>
  </BitsDialog.Portal>
</BitsDialog.Root>

<style>
  .rs-dialog-overlay {
    position: fixed;
    inset: 0;
    z-index: 40;
    background-color: var(--scrim);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
  }

  .rs-dialog-content {
    position: fixed;
    top: 50%;
    left: 50%;
    z-index: 50;
    display: flex;
    flex-direction: column;
    width: min(440px, calc(100vw - 32px));
    max-height: calc(100vh - 48px);
    transform: translate(-50%, -50%);
    border: 1px solid var(--glass-rim);
    border-radius: 20px;
    background-color: var(--bg-glass-elevated);
    backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    -webkit-backdrop-filter: blur(var(--glass-blur-heavy)) saturate(145%);
    box-shadow: var(--shadow-glass-modal);
    color: var(--text-primary);
    overflow: hidden;
  }

  .rs-dialog-header {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 20px 20px 0;
  }

  :global(.rs-dialog-title) {
    margin: 0;
    font-family: var(--font-sans);
    font-size: 16px;
    line-height: 24px;
    font-weight: 600;
    letter-spacing: -0.015em;
    color: var(--text-primary);
  }

  :global(.rs-dialog-description) {
    margin: 4px 0 0;
    font-family: var(--font-sans);
    font-size: 13px;
    line-height: 19px;
    color: var(--text-secondary);
  }

  :global(.rs-dialog-close) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    flex-shrink: 0;
    margin: -2px -4px 0 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    transition: background-color 120ms ease, color 120ms ease;
  }

  :global(.rs-dialog-close:hover) {
    background-color: var(--bg-glass-control);
    color: var(--text-primary);
  }

  .rs-dialog-body {
    padding: 16px 20px;
    overflow-y: auto;
    font-size: 13px;
    line-height: 19px;
    color: var(--text-secondary);
  }

  .rs-dialog-footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 20px 16px;
    border-top: 1px solid var(--border);
  }
</style>
