<script lang="ts">
  import type { Backend } from './lib/backend';
  import { errorText } from './lib/backend';
  import { cloudWho } from './lib/text';
  import type { CloudStatus } from './lib/types';
  import CloudConnect from './CloudConnect.svelte';
  import CloudIcmList from './CloudIcmList.svelte';
  import StateMark from './StateMark.svelte';

  let {
    backend,
    problem,
    sleep,
    cloud,
    cloudError,
    cloudChecking = false,
    oncloud,
    onchosen,
  }: {
    backend: Backend;
    problem: string | null;
    sleep?: (ms: number) => Promise<void>;
    cloud: CloudStatus | null;
    cloudError: string | null;
    /** The ask to the cloud is still on its way. */
    cloudChecking?: boolean;
    oncloud: (next: CloudStatus) => void;
    onchosen: () => void;
  } = $props();

  let error = $state<string | null>(null);

  async function chooseFolder() {
    error = null;
    try {
      const icm = await backend.chooseFolder();
      if (icm) onchosen();
    } catch (e) {
      error = errorText(e);
    }
  }
</script>

<section class="first">
  <h1>Womit möchtest du arbeiten?</h1>
  {#if problem}
    <p class="error" role="alert">{problem}</p>
  {/if}

  <div class="way">
    <h2>Aus deiner Cloud</h2>
    {#if cloud?.state === 'connected'}
      {@const who = cloudWho(cloud)}
      <p class="with-mark"><StateMark tone="good" />Verbunden mit {cloud.origin}.</p>
      {#if who}<p class="detail">{who}</p>{/if}
      <CloudIcmList {backend} onfolder={chooseFolder} onfetched={() => onchosen()} />
    {:else if cloud?.state === 'unreachable'}
      <p class="with-mark"><StateMark tone="wait" />Verbunden mit {cloud.origin}, gerade nicht erreichbar.</p>
      <p class="detail">{cloud.reason}</p>
    {:else if cloudChecking && !cloud}
      <p class="quiet">Die Verbindung zur Cloud wird geprüft …</p>
    {:else}
      {#if cloud?.state === 'expired'}
        <p class="with-mark"><StateMark tone="bad" />Die Anmeldung an {cloud.origin} ist abgelaufen. Verbinde den Rechner neu.</p>
      {:else if cloud?.state === 'revoked'}
        <p class="with-mark"><StateMark tone="bad" />{cloud.reason}</p>
      {/if}
      {#if cloudError}
        <p class="error" role="alert">{cloudError}</p>
      {/if}
      <CloudConnect
        {backend}
        {sleep}
        primary={false}
        address={cloud?.state === 'expired' || cloud?.state === 'revoked' ? cloud.origin : ''}
        label={cloud?.state === 'expired' || cloud?.state === 'revoked' ? 'Neu verbinden' : 'Mit der Cloud verbinden'}
        onconnected={(next) => oncloud(next)}
      />
    {/if}
  </div>

  <div class="way">
    <h2>Auf diesem Rechner</h2>
    <p class="quiet">
      Wähle den Ordner, in dem dein Workspace liegt. Nennt dein Workspace Werkzeuge, zeigt dir die App, welche
      installiert und angemeldet sind.
    </p>
    <div class="buttons">
      <button type="button" class="primary" onclick={chooseFolder}>Ordner auf diesem Rechner wählen</button>
    </div>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
  </div>
</section>
