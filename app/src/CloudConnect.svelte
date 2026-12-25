<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { Backend } from './lib/backend';
  import { errorText } from './lib/backend';
  import type { BrowserStart, CloudStatus, DeviceStart } from './lib/types';

  let {
    backend,
    label,
    address: initial = '',
    primary = true,
    sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms)),
    onconnected,
    oncancel,
  }: {
    backend: Backend;
    label: string;
    /** A known address, such as the cloud whose sign-in expired. */
    address?: string;
    /** Whether connecting is the main action of its screen. */
    primary?: boolean;
    sleep?: (ms: number) => Promise<void>;
    onconnected: (status: CloudStatus) => void;
    oncancel?: () => void;
  } = $props();

  // svelte-ignore state_referenced_locally
  let address = $state(initial);
  /** The sign-in in the browser that waits for the confirmation. */
  let browser = $state<BrowserStart | null>(null);
  /** The device code that waits, after «Mit Code verbinden». */
  let started = $state<DeviceStart | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** Bumped on cancel, on a switch to the code and when the form goes away,
   * so a wait or a poll loop that ends later stops. */
  let round = 0;
  let copied = $state<string | null>(null);

  onDestroy(() => {
    if (browser) void backend.cancelCloudBrowser().catch(() => {});
    round++;
  });

  function connected(status: CloudStatus) {
    browser = null;
    started = null;
    busy = false;
    onconnected(status);
  }

  /** «Verbinden»: the cloud opens in the browser, the app waits for its answer. */
  async function connect(event: SubmitEvent) {
    event.preventDefault();
    error = null;
    copied = null;
    busy = true;
    const mine = ++round;
    try {
      browser = await backend.cloudBrowserStart(address);
    } catch (e) {
      busy = false;
      error = errorText(e);
      return;
    }
    try {
      const status = await backend.cloudBrowserWait();
      // A confirmation that arrives after a cancel still connected the
      // machine: the window says so instead of hiding it.
      connected(status);
    } catch (e) {
      if (mine !== round) return;
      browser = null;
      busy = false;
      error = errorText(e);
    }
  }

  /** «Mit Code verbinden»: ends the wait for the browser and shows a code. */
  async function withCode() {
    round++;
    browser = null;
    copied = null;
    error = null;
    busy = true;
    try {
      await backend.cancelCloudBrowser();
    } catch {
      // Nothing waits any more; the code starts anyway.
    }
    try {
      started = await backend.cloudConnect(address);
    } catch (e) {
      error = errorText(e);
      busy = false;
      return;
    }
    const mine = ++round;
    let wait = started.interval;
    while (mine === round) {
      await sleep(wait * 1000);
      if (mine !== round) return;
      try {
        const poll = await backend.cloudPoll();
        if (poll.state === 'connected') {
          connected({
            state: 'connected',
            origin: poll.origin,
            credential: poll.credential,
            person: null,
            device: null,
          });
          return;
        }
        if (mine !== round) return;
        if (poll.state === 'waiting') {
          wait = poll.interval;
        } else {
          started = null;
          busy = false;
          error = 'Der Code ist abgelaufen. Verbinde noch einmal.';
          return;
        }
      } catch (e) {
        started = null;
        busy = false;
        error = errorText(e);
        return;
      }
    }
  }

  async function openBrowser() {
    error = null;
    try {
      await backend.openVerifyUrl();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function copy(text: string, what: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = `${what} ist kopiert.`;
    } catch {
      copied = `Kopieren ging nicht. Markiere ${what === 'Der Code' ? 'den Code' : 'die Adresse'} und kopiere von Hand.`;
    }
  }

  function cancel() {
    round++;
    if (browser) void backend.cancelCloudBrowser().catch(() => {});
    copied = null;
    browser = null;
    started = null;
    busy = false;
    oncancel?.();
  }
</script>

{#if browser}
  <div class="code" role="status">
    {#if browser.manual_url}
      <p>Der Browser liess sich nicht öffnen. Kopiere diese Adresse in deinen Browser und bestätige dort «Diesen Laptop verbinden?».</p>
      <p class="url manual">{browser.manual_url}</p>
      <div class="buttons">
        <button type="button" class="primary" onclick={() => copy(browser!.manual_url!, 'Die Adresse')}>Adresse kopieren</button>
        <button type="button" onclick={cancel}>Abbrechen</button>
      </div>
    {:else}
      <p>Deine Cloud ist im Browser offen. Melde dich dort an und bestätige «Diesen Laptop verbinden?».</p>
      <div class="buttons">
        <button type="button" onclick={cancel}>Abbrechen</button>
      </div>
    {/if}
    {#if copied}<p class="quiet">{copied}</p>{/if}
    <p class="quiet">
      Die App wartet auf die Bestätigung, höchstens zehn Minuten. Kein Browser auf diesem Rechner?
      <button type="button" class="link" onclick={withCode}>Mit Code verbinden</button>
    </p>
  </div>
{:else if started}
  <div class="code" role="status">
    <p>Bestätige diesen Code in deiner Cloud unter <span class="url">{started.verify_url}</span>.</p>
    <p class="usercode"><span class="sr-only">Code: </span>{started.user_code}</p>
    <div class="buttons">
      <button type="button" class="primary" onclick={openBrowser}>Im Browser öffnen</button>
      <button type="button" onclick={() => copy(started!.user_code, 'Der Code')}>Code kopieren</button>
      <button type="button" onclick={cancel}>Abbrechen</button>
    </div>
    {#if copied}<p class="quiet">{copied}</p>{/if}
    <p class="quiet">
      Die App wartet auf die Bestätigung. Mit einem Code zeigt die Cloud diesem Rechner die Liste der Workspaces
      nicht.
    </p>
  </div>
{:else}
  <form class="connect" onsubmit={connect}>
    <label>
      <span>Adresse deiner Cloud:</span>
      <input
        type="text"
        inputmode="url"
        name="address"
        placeholder="name.wirdrei.cloud"
        autocomplete="off"
        spellcheck="false"
        bind:value={address}
      />
    </label>
    <div class="buttons">
      <button type="submit" class:primary disabled={busy}>{label}</button>
      {#if oncancel}
        <button type="button" onclick={cancel}>Abbrechen</button>
      {/if}
    </div>
  </form>
{/if}
{#if error}
  <p class="error" role="alert">{error}</p>
{/if}
