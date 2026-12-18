<script lang="ts">
  import type { Tone } from './lib/text';

  /** The sign in front of a state. Each tone has its own shape, so a state
   * reads without its colour: tick, full dot, empty ring, exclamation mark. */
  let { tone }: { tone: Tone } = $props();
</script>

<svg class="mark {tone}" viewBox="0 0 14 14" aria-hidden="true" focusable="false">
  {#if tone === 'good'}
    <circle cx="7" cy="7" r="7" fill="currentColor" />
    <path class="glyph" d="M4 7.3 6.1 9.3 10 5" fill="none" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
  {:else if tone === 'wait'}
    <circle cx="7" cy="7" r="4.5" fill="currentColor" />
  {:else if tone === 'off'}
    <circle cx="7" cy="7" r="5" fill="none" stroke="currentColor" stroke-width="1.5" />
  {:else}
    <circle cx="7" cy="7" r="7" fill="currentColor" />
    <path class="glyph" d="M7 3.6v4.1M7 10.2v.2" fill="none" stroke-width="1.8" stroke-linecap="round" />
  {/if}
</svg>
