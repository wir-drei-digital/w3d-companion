<script lang="ts">
  import { onMount } from 'svelte';
  import type { Backend } from './lib/backend';
  import { errorCode, errorText } from './lib/backend';
  import type { CloudStatus, Status } from './lib/types';
  import FirstScreen from './FirstScreen.svelte';
  import MainScreen from './MainScreen.svelte';

  let { backend, sleep }: { backend: Backend; sleep?: (ms: number) => Promise<void> } = $props();

  let phase = $state<'loading' | 'first' | 'main'>('loading');
  let status = $state<Status | null>(null);
  /** Why the remembered ICM cannot be read, shown on the first screen. */
  let problem = $state<string | null>(null);
  let note = $state<string | null>(null);
  /** The cloud as the core last answered; asked only on open and on «Neu prüfen». */
  let cloud = $state<CloudStatus | null>(null);
  let cloudError = $state<string | null>(null);
  /** The ask to the cloud runs; the tools do not wait for it. */
  let cloudChecking = $state(false);
  /** Bumped per ask, so an older answer that arrives late is dropped. */
  let cloudRound = 0;

  async function loadCloud() {
    const mine = ++cloudRound;
    cloudChecking = true;
    try {
      const next = await backend.cloudStatus();
      if (mine !== cloudRound) return;
      cloud = next;
      cloudError = null;
    } catch (e) {
      if (mine !== cloudRound) return;
      cloud = null;
      cloudError = errorText(e);
    } finally {
      if (mine === cloudRound) cloudChecking = false;
    }
  }

  /** `withCloud` asks the cloud too: every ask renews its token, so only on
   * open and on «Neu prüfen». The tools show without waiting for the cloud. */
  async function load(withCloud = false) {
    if (withCloud) void loadCloud();
    try {
      status = await backend.status();
      problem = null;
      phase = 'main';
    } catch (e) {
      status = null;
      problem = errorCode(e) === 'no_icm' ? null : errorText(e);
      phase = 'first';
    }
  }

  const setCloud = (next: CloudStatus) => {
    // What the person just did wins over an ask still on its way.
    cloudRound++;
    cloudChecking = false;
    cloud = next;
    cloudError = null;
  };

  onMount(async () => {
    note = await backend.setupNote().catch(() => null);
    await load(true);
  });
</script>

<main>
  {#if note}
    <div class="note" role="status">
      <p>{note}</p>
      <button type="button" onclick={() => (note = null)}>Ausblenden</button>
    </div>
  {/if}
  {#if phase === 'loading'}
    <p class="quiet">Die Werkzeuge werden geprüft …</p>
  {:else if phase === 'first'}
    <FirstScreen {backend} {problem} {sleep} {cloud} {cloudError} {cloudChecking} oncloud={setCloud} onchosen={() => load()} />
  {:else if status}
    <MainScreen {backend} {status} {sleep} {cloud} {cloudError} {cloudChecking} oncloud={setCloud} onreload={load} />
  {/if}
</main>
