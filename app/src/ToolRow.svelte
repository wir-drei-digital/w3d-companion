<script lang="ts">
  import type { Action, Busy } from './lib/text';
  import { authShown, buttonLabel, installShown, moreActions, primaryAction, summary } from './lib/text';
  import type { Hint, ToolStatus } from './lib/types';
  import StateMark from './StateMark.svelte';

  let {
    tool,
    busy,
    error,
    message,
    hints,
    line = null,
    onaction,
    onkey,
    oncancel,
  }: {
    tool: ToolStatus;
    busy: Busy;
    error: string | null;
    message: string | null;
    hints: Hint[];
    /** The last line of a running sign-in in the browser. */
    line?: string | null;
    onaction: (action: Action) => void;
    /** The key from the password field; the field is empty before this runs. */
    onkey: (key: string) => void;
    oncancel: () => void;
  } = $props();

  let keyOpen = $state(false);
  let keyInput = $state<HTMLInputElement | null>(null);
  let keyError = $state<string | null>(null);
  let busyEl = $state<HTMLElement | null>(null);
  let buttonsEl = $state<HTMLElement | null>(null);
  /** A button of this row was pressed: focus follows to the busy text and back. */
  let keepFocus = false;

  $effect(() => {
    // Read the state first, so the effect runs again when it changes.
    const working = busy;
    const busyText = busyEl;
    const box = buttonsEl;
    if (!keepFocus) return;
    if (working && busyText) {
      busyText.focus();
    } else if (!working && box) {
      const first = box.querySelector('button');
      if (first) first.focus();
      keepFocus = false;
    }
  });

  const shown = $derived(installShown(tool));
  const auth = $derived(authShown(tool));
  const state = $derived(summary(tool));
  const primary = $derived(primaryAction(tool));
  const rest = $derived(moreActions(tool));
  /** The long sentences of a row: where the program lies, why something is unknown. */
  const details = $derived(
    [shown.detail, auth?.detail ?? null, ...tool.hints.map((h) => h.message)].filter(
      (text): text is string => !!text,
    ),
  );
  const hasMore = $derived(rest.length > 0 || details.length > 0 || state.hidden.length > 0);
  let moreOpen = $state(false);
  /** The rare actions show only while nothing runs in the row. */
  const showRest = $derived(!busy && !keyOpen && rest.length > 0);
  const moreId = $derived(`more-${tool.id}`);
  const busyText: Record<string, string> = {
    install: 'Wird installiert …',
    update: 'Wird aktualisiert …',
    login: 'Wird angemeldet …',
    logout: 'Wird abgemeldet …',
    browser: 'Wartet auf die Anmeldung im Browser …',
  };

  function press(action: Action) {
    if (action === 'login' && tool.login.kind === 'key') {
      keyError = null;
      keyOpen = true;
      queueMicrotask(() => keyInput?.focus());
      return;
    }
    keepFocus = true;
    onaction(action);
  }

  function submitKey(event: SubmitEvent) {
    event.preventDefault();
    if (!keyInput) return;
    // Read once, empty the field at once, keep it nowhere on the page.
    const key = keyInput.value;
    keyInput.value = '';
    if (!key.trim()) {
      const field = tool.login.kind === 'key' ? tool.login.field : 'Schlüssel';
      keyError = `Das Feld «${field}» ist leer. Füge den Wert ein, dann melde dich an.`;
      keyInput.focus();
      return;
    }
    keyError = null;
    keyOpen = false;
    keepFocus = true;
    onkey(key);
  }

  function closeKey() {
    if (keyInput) keyInput.value = '';
    keyError = null;
    keyOpen = false;
  }

</script>

<li class="tool" data-tool={tool.id} aria-label={tool.title}>
  <div class="row">
    <div class="what">
      <p class="name">
        <span class="title">{tool.title}</span>
        {#if shown.version}<span class="version">{shown.version}</span>{/if}
      </p>
      {#if tool.description}<p class="description">{tool.description}</p>{/if}
    </div>
    <div class="state">
      {#if busy}
        <span class="busy" role="status" tabindex="-1" bind:this={busyEl}>{busyText[busy]}</span>
      {:else if state.calm}
        <p class="with-mark calm">
          <StateMark tone="good" /><span
            >{#each state.shown as item, i}<span>{item.text}</span>{#if i < state.shown.length - 1},{' '}{/if}{/each}</span
          >
        </p>
      {:else}
        {#each state.shown as item}
          <p class="with-mark"><StateMark tone={item.tone} />{item.text}</p>
        {/each}
      {/if}
    </div>
    <div class="act" bind:this={buttonsEl}>
      <span class="main-action">
        {#if busy === 'browser'}
          <button type="button" class="soft" onclick={oncancel}>Abbrechen</button>
        {:else if !busy && !keyOpen && primary}
          <button type="button" class="soft" onclick={() => press(primary)}>{buttonLabel(tool, primary)}</button>
        {/if}
      </span>
      {#if hasMore}
        <button
          type="button"
          class="icon"
          aria-expanded={moreOpen}
          aria-controls={moreId}
          aria-label="Mehr zu {tool.title}"
          onclick={() => (moreOpen = !moreOpen)}
        >
          <svg viewBox="0 0 12 12" aria-hidden="true" focusable="false">
            <path d="M2.5 4.5 6 8l3.5-3.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/if}
    </div>
  </div>
  {#if busy === 'browser' && line}
    <p class="detail">Im Browser: <span class="login-line">{line}</span></p>
  {/if}
  {#if moreOpen && (state.hidden.length || details.length || showRest)}
    <div class="more" id={moreId}>
      {#each state.hidden as item}
        <p class="with-mark"><StateMark tone={item.tone} />{item.text}</p>
      {/each}
      {#each details as text}
        <p class="detail">{text}</p>
      {/each}
      {#if showRest}
        <div class="buttons">
          {#each rest as action}
            <button type="button" class="soft" onclick={() => press(action)}>{buttonLabel(tool, action)}</button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}
  {#each hints as hint}
    <p class="detail">{hint.message}</p>
  {/each}
  {#if keyOpen && tool.login.kind === 'key'}
    <form class="key" onsubmit={submitKey}>
      <label>
        <span>{tool.login.field}</span>
        <input type="password" name="key" autocomplete="off" spellcheck="false" bind:this={keyInput} />
      </label>
      <div class="buttons">
        <button type="submit" class="primary">Anmelden</button>
        <button type="button" onclick={closeKey}>Abbrechen</button>
      </div>
      {#if keyError}
        <p class="error" role="alert">{keyError}</p>
      {/if}
      <p class="quiet">Der Schlüssel geht direkt an {tool.title} und bleibt nirgends sonst.</p>
    </form>
  {/if}
  {#if message}
    <p class="detail done" role="status">{message}</p>
  {/if}
  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
</li>
