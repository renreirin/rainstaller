import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/svelte';
import { afterEach } from 'vitest';

if (typeof Element !== 'undefined' && typeof Element.prototype.animate !== 'function') {
  Element.prototype.animate = function () {
    let cancelled = false;
    const animation = {
      onfinish: null as ((ev: Event) => void) | null,
      oncancel: null as ((ev: Event) => void) | null,
      finished: Promise.resolve(),
      cancel() {
        cancelled = true;
      },
      finish() {
        if (!cancelled) animation.onfinish?.(new Event('finish'));
      },
      play() {},
      pause() {},
      reverse() {},
      addEventListener() {},
      removeEventListener() {}
    };
    queueMicrotask(() => {
      if (!cancelled) animation.onfinish?.(new Event('finish'));
    });
    return animation as unknown as Animation;
  };
}

afterEach(() => {
  cleanup();
});
