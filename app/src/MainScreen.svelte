<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import type { Backend } from './lib/backend';
  import { errorText } from './lib/backend';
  import type { Action, Busy } from './lib/text';
  import { cloudWho, needsYou, waitingUpdates } from './lib/text';
  import type { CloudStatus, Hint, Status, ToolStatus } from './lib/types';
  import CloudConnect from './CloudConnect.svelte';
  import CloudIcmList from './CloudIcmList.svelte';
  import StateMark from './StateMark.svelte';
  import ToolRow from './ToolRow.svelte';

  let {
    backend,
    status,
    sleep,
    cloud,
    cloudError,
    cloudChecking = false,
    oncloud,
    onreload,
  }: {
    backend: Backend;
    status: Status;
    sleep?: (ms: number) => Promise<void>;
    /** The answer of `cloud_status` from the last open or «Neu prüfen». */
    cloud: CloudStatus | null;
    cloudError: string | null;
    /** The ask to the cloud is still on its way. */
    cloudChecking?: boolean;
    oncloud: (next: CloudStatus) => void;
    /** `true` asks the cloud too (renews its token), only for «Neu prüfen». */
    onreload: (withCloud?: boolean) => Promise<void>;
  } = $props();

  interface RowState {
    busy: Busy;
    error: string | null;
    message: string | null;
    hints: Hint[];
    /** The last line a running sign-in in the browser printed (address or code). */
    line: string | null;
  }

  // The rows start from the status and then follow what each call returns.
  let tools = $derived<ToolStatus[]>($state.snapshot(status.tools) as ToolStatus[]);
  let rows = $state<Record<string, RowState>>({});
  let connecting = $state(false);
  let showIcms = $state(false);
  let headError = $state<string | null>(null);
  /** What «Trennen» could not do at the cloud. */
  let cloudNote = $state<string | null>(null);
  let checking = $state(false);
  let updatingAll = $state(false);

  const row = (id: string): RowState =>
    rows[id] ?? { busy: null, error: null, message: null, hints: [], line: null };
  const setRow = (id: string, next: Partial<RowState>) => {
    rows[id] = { ...row(id), ...next };
  };
  const put = (next: ToolStatus) => {
    tools = tools.map((t) => (t.id === next.id ? next : t));
  };

  /** Whether anything runs; then the list must not be read again under it. */
  const anyBusy = $derived(updatingAll || Object.values(rows).some((r) => r.busy !== null));

  let stopLines: (() => void) | null = null;
  let gone = false;
  onMount(async () => {
    try {
      const stop = await backend.onLoginLine(({ id, line }) => {
        // Only a row that waits for the browser shows its lines.
        if (row(id).busy === 'browser') setRow(id, { line });
      });
      if (gone) stop();
      else stopLines = stop;
    } catch {
      // Without the lines the row still waits and can be cancelled.
    }
  });
  onDestroy(() => {
    gone = true;
    stopLines?.();
  });

  async function act(tool: ToolStatus, action: Action) {
    const busy: Busy = action === 'login' && tool.login.kind === 'browser' ? 'browser' : action;
    setRow(tool.id, { busy, error: null, message: null, hints: [], line: null });
    try {
      if (action === 'install' || action === 'update') {
        const done = action === 'install' ? await backend.install(tool.id) : await backend.update(tool.id);
        put(done.status);
        setRow(tool.id, { busy: null, message: done.message, hints: done.hints });
      } else if (action === 'login') {
        put((await backend.login(tool.id, null)).status);
        setRow(tool.id, { busy: null, line: null });
      } else {
        put((await backend.logout(tool.id)).status);
        setRow(tool.id, { busy: null });
      }
    } catch (e) {
      // A second sign-in in the browser is refused by the core with its sentence.
      setRow(tool.id, { busy: null, line: null, error: errorText(e) });
    }
  }

  async function withKey(tool: ToolStatus, key: string) {
    setRow(tool.id, { busy: 'login', error: null, message: null, hints: [] });
    try {
      put((await backend.login(tool.id, key)).status);
      setRow(tool.id, { busy: null });
    } catch (e) {
      setRow(tool.id, { busy: null, error: errorText(e) });
    }
  }

  async function cancelLogin() {
    try {
      await backend.cancelLogin();
    } catch {
      // The running sign-in reports the cancel in its own row.
    }
  }

  async function updateAll() {
    updatingAll = true;
    headError = null;
    const waiting = tools.filter((t) => t.update_waits && row(t.id).busy === null).map((t) => t.id);
    for (const id of waiting) setRow(id, { busy: 'update', error: null, message: null, hints: [] });
    try {
      for (const item of await backend.updateAll()) {
        if (item.done) {
          put(item.done.status);
          setRow(item.id, { busy: null, error: null, message: item.done.message, hints: item.done.hints });
        } else {
          setRow(item.id, { busy: null, error: item.error, message: null });
        }
      }
    } catch (e) {
      headError = errorText(e);
    } finally {
      for (const id of waiting) if (row(id).busy === 'update') setRow(id, { busy: null });
      updatingAll = false;
    }
  }

  async function recheck() {
    if (anyBusy) return;
    checking = true;
    headError = null;
    rows = {};
    try {
      await onreload(true);
    } finally {
      checking = false;
    }
  }

  async function chooseFolder() {
    if (anyBusy) return;
    headError = null;
    try {
      if (await backend.chooseFolder()) {
        rows = {};
        await onreload();
      }
    } catch (e) {
      headError = errorText(e);
    }
  }

  async function disconnect() {
    headError = null;
    cloudNote = null;
    try {
      cloudNote = (await backend.cloudDisconnect()).note;
      showIcms = false;
      connecting = false;
      oncloud({ state: 'not_connected' });
    } catch (e) {
      headError = errorText(e);
    }
  }

  const updates = $derived(waitingUpdates(tools));

  /** Tools that need the person first, the calm ones after. The order follows
   * the status as it was last read, so a row stays in its place while the
   * person works in it; «Neu prüfen» sorts anew. */
  const groups = $derived.by(() => {
    const todo = status.tools.filter(needsYou).map((t) => t.id);
    const fine = status.tools.filter((t) => !needsYou(t)).map((t) => t.id);
    return [
      { title: 'Zu tun', ids: todo },
      { title: 'In Ordnung', ids: fine },
    ].filter((group) => group.ids.length > 0);
  });
  const byId = (id: string) => tools.find((t) => t.id === id);
</script>

<header class="head">
  <div class="icm">
    <h1>{status.icm.name}{#if status.icm.version}{' '}<span class="icm-version">{status.icm.version}</span>{/if}</h1>
    <div class="where">
      <p class="path">{status.icm.path}</p>
      <button type="button" class="link" disabled={anyBusy} onclick={chooseFolder}>Anderen Ordner wählen</button>
    </div>
  </div>
  {#if updates >= 2}
    <button type="button" class="primary" disabled={anyBusy} onclick={updateAll}>
      {updatingAll ? 'Wird aktualisiert …' : 'Alle aktualisieren'}
    </button>
  {/if}
</header>

<div class="bar">
  <div class="cloud">
    {#if cloud?.state === 'connected'}
      {@const who = cloudWho(cloud)}
      <div class="cloud-line">
        <p class="with-mark"><StateMark tone="good" />Cloud: verbunden mit {cloud.origin}</p>
        <button type="button" class="link" aria-expanded={showIcms} onclick={() => (showIcms = !showIcms)}>Workspaces der Cloud</button>
        <button type="button" class="link" onclick={disconnect}>Trennen</button>
      </div>
      {#if who}<p class="detail">{who}</p>{/if}
    {:else if cloud?.state === 'revoked'}
      <div class="cloud-line">
        <p class="with-mark"><StateMark tone="bad" />Cloud: nicht mehr verbunden</p>
        {#if !connecting}
          <button type="button" class="link" onclick={() => (connecting = true)}>Neu verbinden</button>
        {/if}
      </div>
      <p class="detail">{cloud.reason}</p>
    {:else if cloud?.state === 'expired'}
      <div class="cloud-line">
        <p class="with-mark"><StateMark tone="bad" />Cloud: Anmeldung abgelaufen</p>
        {#if !connecting}
          <button type="button" class="link" onclick={() => (connecting = true)}>Neu verbinden</button>
          <button type="button" class="link" onclick={disconnect}>Trennen</button>
        {/if}
      </div>
      <p class="detail">{cloud.origin}</p>
    {:else if cloud?.state === 'unreachable'}
      <div class="cloud-line">
        <p class="with-mark"><StateMark tone="wait" />Cloud: verbunden mit {cloud.origin}, gerade nicht erreichbar</p>
        <button type="button" class="link" onclick={disconnect}>Trennen</button>
      </div>
      <p class="detail">{cloud.reason}</p>
    {:else if cloud?.state === 'not_connected'}
      <div class="cloud-line">
        <p class="with-mark"><StateMark tone="off" />Cloud: nicht verbunden</p>
        {#if !connecting}
          <button type="button" class="link" onclick={() => (connecting = true)}>Verbinden</button>
        {/if}
      </div>
    {:else if cloudChecking}
      <p class="with-mark"><StateMark tone="off" />Cloud: wird geprüft …</p>
    {:else}
      <p class="with-mark"><StateMark tone="bad" />Cloud: Stand unbekannt</p>
      {#if cloudError}<p class="detail">{cloudError}</p>{/if}
    {/if}
  </div>
  <div class="links">
    <button type="button" class="link" disabled={checking || anyBusy} onclick={recheck}>Neu prüfen</button>
  </div>
</div>

{#if connecting && (cloud?.state === 'not_connected' || cloud?.state === 'expired' || cloud?.state === 'revoked')}
  <div class="panel">
    <CloudConnect
      {backend}
      {sleep}
      address={cloud.state === 'not_connected' ? '' : cloud.origin}
      label={cloud.state === 'not_connected' ? 'Verbinden' : 'Neu verbinden'}
      onconnected={(next) => {
        connecting = false;
        cloudNote = null;
        oncloud(next);
      }}
      oncancel={() => (connecting = false)}
    />
  </div>
{/if}

{#if showIcms && cloud?.state === 'connected'}
  <div class="panel">
    <CloudIcmList
      {backend}
      busy={anyBusy}
      onfolder={chooseFolder}
      onfetched={async () => {
        showIcms = false;
        rows = {};
        await onreload();
      }}
    />
  </div>
{/if}

{#each status.hints as hint}
  <p class="quiet hint">{hint.message}</p>
{/each}
{#if cloudNote}
  <p class="quiet hint">{cloudNote}</p>
{/if}
{#if headError}
  <p class="error" role="alert">{headError}</p>
{/if}

{#each groups as group (group.title)}
  <section class="group">
    <h2>{group.title}</h2>
    <ul class="tools">
      {#each group.ids as id (id)}
        {@const tool = byId(id)}
        {#if tool}
          {@const r = row(id)}
          <ToolRow
            {tool}
            busy={r.busy}
            error={r.error}
            message={r.message}
            hints={r.hints}
            line={r.line}
            onaction={(a) => act(tool, a)}
            onkey={(k) => withKey(tool, k)}
            oncancel={cancelLogin}
          />
        {/if}
      {/each}
    </ul>
  </section>
{/each}
