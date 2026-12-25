<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { Backend } from './lib/backend';
  import { errorText } from './lib/backend';
  import type { CloudIcm, CloudIcms, IcmInfo } from './lib/types';

  let {
    backend,
    busy = false,
    onfolder,
    onfetched,
  }: {
    backend: Backend;
    busy?: boolean;
    onfolder: () => void;
    /** The ICM is fetched and is now the ICM of the app. */
    onfetched: (icm: IcmInfo) => void;
  } = $props();

  let list = $state<CloudIcms | null>(null);
  let error = $state<string | null>(null);
  /** The ICM git fetches now, and the last line it printed. */
  let fetching = $state<string | null>(null);
  let line = $state<string | null>(null);
  /** The sentence of a failed fetch, in the row it belongs to. */
  let failed = $state<Record<string, string>>({});

  let stopLines: (() => void) | null = null;
  let gone = false;
  onMount(async () => {
    try {
      const stop = await backend.onFetchLine((next) => {
        if (next.id === fetching) line = next.line;
      });
      if (gone) stop();
      else stopLines = stop;
    } catch {
      // Without the lines the row still waits and can be cancelled.
    }
    try {
      list = await backend.cloudIcms();
    } catch (e) {
      error = errorText(e);
    }
  });
  onDestroy(() => {
    gone = true;
    stopLines?.();
  });

  /** The host of the remote, so the person sees where git signs in. */
  const host = (icm: CloudIcm) => {
    try {
      return icm.remote_url ? new URL(icm.remote_url).host : null;
    } catch {
      return null;
    }
  };

  async function fetchIcm(icm: CloudIcm) {
    fetching = icm.id;
    line = null;
    const { [icm.id]: _, ...rest } = failed;
    failed = rest;
    try {
      const info = await backend.cloudFetch(icm.id);
      fetching = null;
      if (info) onfetched(info);
    } catch (e) {
      fetching = null;
      failed = { ...failed, [icm.id]: errorText(e) };
    }
  }

  async function cancel() {
    try {
      await backend.cancelFetch();
    } catch {
      // The running fetch reports the cancel in its own row.
    }
  }
</script>

<section class="cloud-icms" aria-label="Workspaces in deiner Cloud">
  <h2>Workspaces in deiner Cloud</h2>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if !list}
    <p class="quiet">Die Liste wird gelesen …</p>
  {:else}
    {#if list.icms.length}
      <ul class="tools">
        {#each list.icms as icm (icm.id)}
          {@const where = host(icm)}
          <li class="tool" aria-label={icm.name}>
            <div class="row">
              <div class="what">
                <p class="name"><span class="title">{icm.name}</span></p>
                {#if where}<p class="description">{where}</p>{/if}
              </div>
              <div class="state">
                {#if fetching === icm.id}
                  <span class="busy" role="status">Wird geholt …</span>
                {:else if !icm.remote_url}
                  <p class="calm">Die Cloud nennt keine Adresse.</p>
                {/if}
              </div>
              <div class="act">
                <span class="main-action">
                  {#if fetching === icm.id}
                    <button type="button" class="soft" onclick={cancel}>Abbrechen</button>
                  {:else if icm.remote_url}
                    <button
                      type="button"
                      class="soft"
                      disabled={busy || fetching !== null}
                      onclick={() => fetchIcm(icm)}>Holen</button
                    >
                  {/if}
                </span>
              </div>
            </div>
            {#if fetching === icm.id && line}
              <p class="detail"><span class="login-line">{line}</span></p>
            {/if}
            {#if failed[icm.id]}
              <p class="error" role="alert">{failed[icm.id]}</p>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#each list.hints as hint}
      <p class="quiet">{hint.message}</p>
    {/each}
    {#if list.icms.length}
      <p class="quiet">
        «Holen» fragt, wohin der Workspace soll, und legt ihn dort in einen neuen Ordner. Liegt er ausserhalb
        deiner Cloud, zählt deine eigene Anmeldung beim git-Server. Liegt ein Workspace schon auf diesem Rechner?
        <button type="button" class="link" disabled={busy || fetching !== null} onclick={onfolder}>Ordner wählen</button>
      </p>
    {:else}
      <div class="buttons"><button type="button" disabled={busy} onclick={onfolder}>Ordner wählen</button></div>
    {/if}
  {/if}
</section>
