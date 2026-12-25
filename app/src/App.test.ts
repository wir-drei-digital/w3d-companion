import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';
import App from './App.svelte';
import {
  CODE_HINT,
  everyState,
  FakeBackend,
  FETCH_FAILURES,
  NO_MANIFEST,
  scenario,
  SIGN_IN_FAILURES,
  type Scenario,
} from './lib/fake';
import type { ToolStatus } from './lib/types';

afterEach(cleanup);

const now = () => Promise.resolve();

function start(s: Scenario) {
  const backend = new FakeBackend(s);
  render(App, { backend, sleep: now });
  return backend;
}

const row = (title: string) => screen.getByRole('listitem', { name: title });

/** The button that opens what lies under a row, if the row has more. */
const toggleOf = (title: string) =>
  within(row(title))
    .queryAllByRole('button')
    .find((b) => b.hasAttribute('aria-expanded')) ?? null;

/** Opens the details of a row: its hidden state, its sentences, its rare actions. */
function open(title: string) {
  const toggle = toggleOf(title);
  if (toggle && toggle.getAttribute('aria-expanded') === 'false') {
    toggle.click();
    flushSync();
  }
}

/** Every action of a row, the one it shows and those in its details. */
function buttonsOf(title: string): string[] {
  open(title);
  return within(row(title))
    .queryAllByRole('button')
    .filter((b) => !b.hasAttribute('aria-expanded'))
    .map((b) => b.textContent!.trim());
}

/** The text of a row with its details open. */
function whole(title: string): string {
  open(title);
  return row(title).textContent!;
}

/** Presses an action of a row, wherever it sits. */
async function press(title: string, name: string) {
  open(title);
  await fireEvent.click(within(row(title)).getByRole('button', { name }));
}

/** «Verbinden» on the main screen with an address: the sign-in in the browser. */
async function connectInBrowser(address = 'https://muster.wirdrei.cloud') {
  await fireEvent.click(await screen.findByRole('button', { name: 'Verbinden' }));
  await fireEvent.input(screen.getByLabelText('Adresse deiner Cloud:'), { target: { value: address } });
  await fireEvent.click(screen.getByRole('button', { name: 'Verbinden' }));
}

/** The same, then «Mit Code verbinden» while the browser waits: the device code. */
async function viaCode(backend: FakeBackend, address = 'https://muster.wirdrei.cloud') {
  backend.hold('cloud_browser_wait');
  await connectInBrowser(address);
  await fireEvent.click(await screen.findByRole('button', { name: 'Mit Code verbinden' }));
}

describe('without an ICM', () => {
  it('shows the first screen with both ways', async () => {
    start(scenario('first'));
    expect(await screen.findByRole('heading', { name: 'Womit möchtest du arbeiten?' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Mit der Cloud verbinden' })).toBeTruthy();
    expect(screen.getByLabelText('Adresse deiner Cloud:')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Ordner auf diesem Rechner wählen' })).toBeTruthy();
  });

  it('a chosen folder leads to the main screen', async () => {
    const s = scenario('first');
    const main = scenario('main');
    s.folder = main.icm;
    s.tools = main.tools;
    const backend = start(s);
    await fireEvent.click(await screen.findByRole('button', { name: 'Ordner auf diesem Rechner wählen' }));
    expect(await screen.findByRole('heading', { name: /Muster Bau/ })).toBeTruthy();
    expect(backend.names()).toContain('choose_folder');
  });

  it('a closed dialog stays on the first screen', async () => {
    const backend = start(scenario('first'));
    await fireEvent.click(await screen.findByRole('button', { name: 'Ordner auf diesem Rechner wählen' }));
    await waitFor(() => expect(backend.names()).toContain('choose_folder'));
    expect(screen.getByRole('heading', { name: 'Womit möchtest du arbeiten?' })).toBeTruthy();
  });

  it('a remembered ICM that is gone shows its sentence on the first screen', async () => {
    const s = scenario('first');
    const gone =
      'Den Ordner /x deines Workspace gibt es nicht mehr. Wähle den Ordner neu, im Terminal mit: w3d workspace use <ordner>';
    s.failures = { status: gone };
    start(s);
    expect((await screen.findByRole('alert')).textContent).toBe(gone);
    expect(screen.getByRole('button', { name: 'Ordner auf diesem Rechner wählen' })).toBeTruthy();
    expect(screen.queryByText(NO_MANIFEST)).toBeNull();
  });

  it('a folder without icm.toml leads to the main screen with its name and a calm hint', async () => {
    const s = scenario('first');
    s.folder = { name: 'muster-bau', version: null, path: '/Users/anna/muster-bau', manifest: null };
    s.tools = scenario('main').tools;
    start(s);
    await fireEvent.click(await screen.findByRole('button', { name: 'Ordner auf diesem Rechner wählen' }));
    expect(await screen.findByRole('heading', { level: 1, name: 'muster-bau' })).toBeTruthy();
    expect(screen.getByText('/Users/anna/muster-bau')).toBeTruthy();
    expect(screen.getByText(NO_MANIFEST)).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('listitem')).toBeNull();
    // Whoever picked the wrong folder picks another one from here.
    expect(screen.getByRole('button', { name: 'Anderen Ordner wählen' })).toBeTruthy();
  });

  it('something that is no folder stays on the first screen with its sentence', async () => {
    const s = scenario('first');
    const refused = '/x/brief.md ist kein Ordner. Wähle den Ordner, in dem dein Workspace liegt.';
    s.failures = { choose_folder: refused };
    start(s);
    await fireEvent.click(await screen.findByRole('button', { name: 'Ordner auf diesem Rechner wählen' }));
    expect((await screen.findByRole('alert')).textContent).toBe(refused);
    expect(screen.getByRole('heading', { level: 1, name: 'Womit möchtest du arbeiten?' })).toBeTruthy();
  });

  it('the first screen does not ask for an icm.toml', async () => {
    start(scenario('first'));
    const text = (await screen.findByText(/Wähle den Ordner, in dem dein Workspace liegt/)).textContent!;
    expect(text).not.toContain('erkennt');
  });

  it('connects in the browser and offers «Holen» for each ICM of the cloud', async () => {
    const s = scenario('first');
    s.cloudIcms = cloudList();
    const backend = start(s);
    await fireEvent.input(await screen.findByLabelText('Adresse deiner Cloud:'), {
      target: { value: 'https://muster.wirdrei.cloud' },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Mit der Cloud verbinden' }));
    expect(await screen.findByText('Verbunden mit https://muster.wirdrei.cloud.')).toBeTruthy();
    expect(screen.getByText(/Anna Muster/).textContent).toContain('Annas-MacBook-Pro');
    expect(await within(await screen.findByRole('listitem', { name: 'Muster Bau' })).findByRole('button', { name: 'Holen' })).toBeTruthy();
    expect(screen.getByText(/Liegt ein Workspace schon auf diesem Rechner/)).toBeTruthy();
    expect(backend.names()).toEqual(
      expect.arrayContaining(['cloud_browser_start', 'cloud_browser_wait', 'cloud_icms']),
    );
    expect(backend.names()).not.toContain('cloud_connect');
  });
});

const cloudList = () => ({
  icms: [
    { id: 'icm_1', name: 'Muster Bau', remote_url: 'https://git.muster.ch/muster/muster-bau.git' },
    { id: 'icm_2', name: 'Muster Treuhand', remote_url: 'https://git.muster.ch/muster/treuhand.git' },
  ],
  hints: [],
});

describe('fetching an ICM of the cloud', () => {
  const connectedFirst = () => {
    const s = scenario('first');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudIcms = cloudList();
    return s;
  };
  const icmRow = (name: string) => screen.findByRole('listitem', { name });
  const holen = async (name: string) =>
    fireEvent.click(within(await icmRow(name)).getByRole('button', { name: 'Holen' }));

  it('each ICM is a quiet row with its host and one «Holen» in the same place', async () => {
    start(connectedFirst());
    const plan = await icmRow('Muster Bau');
    expect(plan.textContent).toContain('git.muster.ch');
    expect(within(plan).getAllByRole('button').map((b) => b.textContent!.trim())).toEqual(['Holen']);
    const other = await icmRow('Muster Treuhand');
    expect(within(other).getAllByRole('button').map((b) => b.textContent!.trim())).toEqual(['Holen']);
  });

  it('«Holen» asks for a place, fetches, and the app switches to that ICM', async () => {
    const backend = start(connectedFirst());
    await holen('Muster Bau');
    expect(await screen.findByRole('heading', { level: 1, name: /Muster Bau/ })).toBeTruthy();
    expect(screen.getByText('/Users/anna/Dokumente/muster-bau')).toBeTruthy();
    expect(backend.calls.find((c) => c.name === 'cloud_fetch')!.args).toEqual(['icm_1']);
  });

  it('an ICM without icm.toml is fetched too and shows its name and a calm hint', async () => {
    const s = connectedFirst();
    s.fetchedWithoutManifest = true;
    start(s);
    await holen('Muster Bau');
    expect(await screen.findByRole('heading', { level: 1, name: 'muster-bau' })).toBeTruthy();
    expect(screen.getByText(NO_MANIFEST)).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('a closed dialog changes nothing', async () => {
    const s = connectedFirst();
    s.fetchPlace = null;
    const backend = start(s);
    await holen('Muster Bau');
    await waitFor(() => expect(backend.names()).toContain('cloud_fetch'));
    expect(within(await icmRow('Muster Bau')).getByRole('button', { name: 'Holen' })).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: 'Womit möchtest du arbeiten?' })).toBeTruthy();
  });

  it('while git fetches: a calm waiting line, the last line of git, «Abbrechen», no second «Holen»', async () => {
    const s = connectedFirst();
    const backend = start(s);
    backend.hold('cloud_fetch');
    await holen('Muster Bau');
    const plan = await icmRow('Muster Bau');
    expect(await within(plan).findByText('Wird geholt …')).toBeTruthy();
    backend.emitFetchLine('icm_1', "Cloning into 'muster-bau'...");
    expect(await within(plan).findByText("Cloning into 'muster-bau'...")).toBeTruthy();
    const other = await icmRow('Muster Treuhand');
    expect((within(other).getByRole('button', { name: 'Holen' }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(within(plan).getByRole('button', { name: 'Abbrechen' }));
    expect(backend.names()).toContain('cancel_fetch');
    expect((await within(plan).findByRole('alert')).textContent).toContain('abgebrochen');
    expect((within(other).getByRole('button', { name: 'Holen' }) as HTMLButtonElement).disabled).toBe(false);
  });

  for (const [what, message] of Object.entries(FETCH_FAILURES)) {
    it(`a failure stays in its row with the sentence of the core: ${what}`, async () => {
      const s = connectedFirst();
      s.failures = { 'cloud_fetch:icm_1': message };
      start(s);
      await holen('Muster Bau');
      const plan = await icmRow('Muster Bau');
      expect((await within(plan).findByRole('alert')).textContent).toBe(message);
      expect(within(plan).getByRole('button', { name: 'Holen' })).toBeTruthy();
      const other = await icmRow('Muster Treuhand');
      expect((within(other).getByRole('button', { name: 'Holen' }) as HTMLButtonElement).disabled).toBe(false);
    });
  }

  it('an ICM without an address of its git has no «Holen»', async () => {
    const s = connectedFirst();
    s.cloudIcms = { icms: [{ id: 'icm_3', name: 'Ohne Git', remote_url: null }], hints: [] };
    start(s);
    const row = await icmRow('Ohne Git');
    expect(within(row).queryByRole('button')).toBeNull();
    expect(row.textContent).toContain('Die Cloud nennt keine Adresse');
  });

  it('from the main screen: the list of the cloud fetches and switches too', async () => {
    const s = scenario('connected');
    s.cloudIcms = cloudList();
    start(s);
    await fireEvent.click(await screen.findByRole('button', { name: 'Workspaces der Cloud' }));
    await holen('Muster Treuhand');
    expect(await screen.findByText('/Users/anna/Dokumente/muster-treuhand')).toBeTruthy();
    expect(screen.getByRole('heading', { level: 1, name: /Muster Treuhand/ })).toBeTruthy();
  });
});

describe('with an ICM', () => {
  it('shows name, version, path and the cloud state', async () => {
    start(scenario('main'));
    expect(await screen.findByRole('heading', { name: 'Muster Bau 1.2.0' })).toBeTruthy();
    expect(screen.getByText('/Users/anna/Dokumente/muster-bau')).toBeTruthy();
    expect(screen.getByText('Cloud: nicht verbunden')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Verbinden' })).toBeTruthy();
  });

  const cases: [string, string[], string[]][] = [
    // title, texts in the row, exactly these buttons
    ['bexio', ['0.1.0', 'aktuell', 'angemeldet'], ['Abmelden']],
    ['Outlook', ['Update auf 0.2.0', 'nicht angemeldet'], ['Aktualisieren', 'Anmelden']],
    ['Twenty CRM', ['nicht installiert'], ['Installieren']],
    [
      'Klaviyo',
      [
        'funktioniert (alter Ordner der Workspaces)',
        'Liegt in /Users/anna/Library/Application Support/icm/klaviyo und funktioniert dort',
        'Anmeldung unbekannt',
        'Die Anmeldung liess sich nicht prüfen. Die Abfrage',
      ],
      ['Anmelden', 'Nach ~/.icm/bin holen'],
    ],
    ['Google Ads', ['neuer als die geprüfte Version 0.4.0', 'angemeldet'], ['Abmelden']],
    ['Mail und Kalender', ['vom Workspace mitgebracht', 'Die Anmeldung prüft der Workspace selbst.'], []],
    ['board', ['nicht lesbar', 'Es fehlt «bin»'], []],
  ];

  it.each(cases)('the row of %s', async (title, texts, buttons) => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(buttonsOf(title)).toEqual(buttons);
    for (const text of texts) expect(row(title).textContent).toContain(text);
  });

  it('a missing tool shows no sign-in', async () => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(row('Twenty CRM').textContent).not.toContain('angemeldet');
  });

  it('install calls the core and shows the new state', async () => {
    const s = scenario('main');
    s.failures = {};
    const backend = start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Twenty CRM', 'Installieren');
    await waitFor(() => expect(whole('Twenty CRM')).toContain('aktuell'));
    expect(backend.calls.filter((c) => c.name === 'install')).toEqual([{ name: 'install', args: ['twentycrm'] }]);
    expect(row('Twenty CRM').textContent).toContain('ist installiert');
  });

  it('an error of the backend stands in the row and the rest stays usable', async () => {
    const backend = start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Twenty CRM', 'Installieren');
    const alert = await within(row('Twenty CRM')).findByRole('alert');
    expect(alert.textContent).toMatch(/^Für diesen Rechner gibt es noch keine Version\./);
    expect(buttonsOf('Twenty CRM')).toEqual(['Installieren']);
    await press('Outlook', 'Aktualisieren');
    await waitFor(() => expect(whole('Outlook')).toContain('aktuell'));
    expect(backend.names()).toContain('update');
  });

  it('sign-in in the browser waits in the row and can be cancelled', async () => {
    const backend = start(scenario('main'));
    backend.holdBrowserLogin = true;
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Outlook', 'Anmelden');
    expect(await within(row('Outlook')).findByText('Wartet auf die Anmeldung im Browser …')).toBeTruthy();
    expect(backend.calls.find((c) => c.name === 'login')).toEqual({ name: 'login', args: ['m365', null] });
    backend.finishLogin();
    await waitFor(() => expect(buttonsOf('Outlook')).toEqual(['Aktualisieren', 'Abmelden']));
    expect(row('Outlook').textContent).toContain('angemeldet');

    await press('Outlook', 'Abmelden');
    await waitFor(() => expect(buttonsOf('Outlook')).toEqual(['Aktualisieren', 'Anmelden']));
    backend.holdBrowserLogin = true;
    await press('Outlook', 'Anmelden');
    await fireEvent.click(await within(row('Outlook')).findByRole('button', { name: 'Abbrechen' }));
    expect(backend.names()).toContain('cancel_login');
  });

  it('sign-in with a key opens a password field and keeps the key nowhere', async () => {
    const s = scenario('main');
    s.tools = everyState().map((t): ToolStatus =>
      t.id === 'twentycrm'
        ? { ...t, install: { state: 'installed', version: '0.1.0', path: '/x' }, auth: { state: 'signed_out' } }
        : t,
    );
    const backend = start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Twenty CRM', 'Anmelden');
    const field = within(row('Twenty CRM')).getByLabelText('API-Schlüssel') as HTMLInputElement;
    expect(field.type).toBe('password');
    await fireEvent.input(field, { target: { value: 'geheim-1234' } });
    await fireEvent.submit(field.closest('form')!);
    expect(field.value).toBe('');
    await waitFor(() => expect(buttonsOf('Twenty CRM')).toEqual(['Abmelden']));
    expect(backend.keys).toEqual(['geheim-1234']);
    expect(document.body.innerHTML).not.toContain('geheim');
    expect(JSON.stringify(backend.calls)).not.toContain('geheim');
    expect(within(row('Twenty CRM')).queryByLabelText('API-Schlüssel')).toBeNull();
  });

  it('«Alle aktualisieren» appears from two waiting updates on', async () => {
    const backend = start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await fireEvent.click(screen.getByRole('button', { name: 'Alle aktualisieren' }));
    await waitFor(() => expect(whole('Meta Ads')).toContain('aktuell'));
    expect(whole('Outlook')).toContain('aktuell');
    expect(backend.names()).toContain('update_all');
    expect(screen.queryByRole('button', { name: 'Alle aktualisieren' })).toBeNull();
  });

  it('which tool waits for an update is the answer of the core', async () => {
    const s = scenario('main');
    s.tools = everyState()
      .filter((t) => t.id !== 'metaads')
      .map((t) => (t.id === 'klaviyo' ? { ...t, update_waits: true } : t));
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(screen.getByRole('button', { name: 'Alle aktualisieren' })).toBeTruthy();
  });

  it('one waiting update shows no «Alle aktualisieren»', async () => {
    const s = scenario('main');
    s.tools = everyState().filter((t) => t.id !== 'metaads');
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(screen.queryByRole('button', { name: 'Alle aktualisieren' })).toBeNull();
  });

  it('«Alle aktualisieren» puts a failure into its row', async () => {
    const s = scenario('main');
    s.failures = { 'update:metaads': 'Die Prüfsumme stimmt nicht.' };
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await fireEvent.click(screen.getByRole('button', { name: 'Alle aktualisieren' }));
    expect((await within(row('Meta Ads')).findByRole('alert')).textContent).toContain('Prüfsumme');
    await waitFor(() => expect(whole('Outlook')).toContain('aktuell'));
  });

  it('«Neu prüfen» reads the status again', async () => {
    const backend = start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await fireEvent.click(screen.getByRole('button', { name: 'Neu prüfen' }));
    await waitFor(() => expect(backend.names().filter((n) => n === 'status').length).toBe(2));
  });

  it('cloud: «Verbinden» waits for the browser, then shows who and «Trennen»', async () => {
    const s = scenario('cloud-list');
    s.cloud = null;
    const backend = start(s);
    backend.hold('cloud_browser_wait');
    await fireEvent.click(await screen.findByRole('button', { name: 'Verbinden' }));
    await fireEvent.input(screen.getByLabelText('Adresse deiner Cloud:'), {
      target: { value: 'https://muster.wirdrei.cloud' },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Verbinden' }));
    const waiting = await screen.findByRole('status');
    expect(waiting.textContent).toContain('Diesen Laptop verbinden?');
    expect(within(waiting).getByRole('button', { name: 'Abbrechen' })).toBeTruthy();
    expect(within(waiting).getByRole('button', { name: 'Mit Code verbinden' })).toBeTruthy();
    expect(backend.calls.find((c) => c.name === 'cloud_browser_start')?.args).toEqual([
      'https://muster.wirdrei.cloud',
    ]);
    backend.open('cloud_browser_wait');
    expect(await screen.findByText('Cloud: verbunden mit https://muster.wirdrei.cloud')).toBeTruthy();
    expect(screen.getByText(/Als Anna Muster/).textContent).toContain('Annas-MacBook-Pro');
    await fireEvent.click(screen.getByRole('button', { name: 'Workspaces der Cloud' }));
    expect(await screen.findByRole('listitem', { name: 'Muster Bau' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Trennen' }));
    expect(await screen.findByText('Cloud: nicht verbunden')).toBeTruthy();
    expect(backend.names()).toContain('cloud_disconnect');
  });

  it('cloud: «Mit Code verbinden» ends the wait for the browser and shows the code', async () => {
    const s = scenario('main');
    s.polls = [{ state: 'waiting', interval: 1 }, { state: 'connected', origin: 'https://muster.wirdrei.cloud', credential: 'runner' }];
    const backend = new FakeBackend(s);
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    let sleeps = 0;
    render(App, {
      backend,
      sleep: () => (sleeps++ === 0 ? held : Promise.resolve()),
    });
    await viaCode(backend);
    expect(await screen.findByText('WXYZ-2345')).toBeTruthy();
    expect(backend.names()).toContain('cancel_cloud_browser');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByText(/Bestätige diesen Code in deiner Cloud unter/).textContent).toContain(
      'https://muster.wirdrei.cloud/connect/device',
    );
    release();
    expect(await screen.findByText('Cloud: verbunden mit https://muster.wirdrei.cloud')).toBeTruthy();
    // Connected by code: the cloud names nobody, and the list says why it stays empty.
    expect(screen.queryByText(/Als /)).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'Workspaces der Cloud' }));
    expect(await screen.findByText(CODE_HINT)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Ordner wählen' })).toBeTruthy();
  });

  it('cloud: «Abbrechen» stops the wait for the browser and frees the form', async () => {
    const backend = start(scenario('main'));
    backend.hold('cloud_browser_wait');
    await connectInBrowser();
    await fireEvent.click(within(await screen.findByRole('status')).getByRole('button', { name: 'Abbrechen' }));
    await waitFor(() => expect(backend.names()).toContain('cancel_cloud_browser'));
    expect(await screen.findByText('Cloud: nicht verbunden')).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('cloud: without a browser the address waits to be copied', async () => {
    const backend = start({ ...scenario('main'), browserOpens: false });
    backend.hold('cloud_browser_wait');
    await connectInBrowser();
    const waiting = await screen.findByRole('status');
    expect(waiting.textContent).toContain('Der Browser liess sich nicht öffnen');
    expect(waiting.textContent).toContain('https://muster.wirdrei.cloud/connect/device?port=51234');
    expect(within(waiting).getByRole('button', { name: 'Adresse kopieren' })).toBeTruthy();
    expect(within(waiting).getByRole('button', { name: 'Mit Code verbinden' })).toBeTruthy();
  });

  for (const [name, sentence] of Object.entries(SIGN_IN_FAILURES)) {
    it(`cloud: ${name} shows its sentence and the form again`, async () => {
      const s = scenario('main');
      s.failures = { [name === 'kein Port' ? 'cloud_browser_start' : 'cloud_browser_wait']: sentence };
      start(s);
      await connectInBrowser();
      expect((await screen.findByRole('alert')).textContent).toBe(sentence);
      expect(screen.getByLabelText('Adresse deiner Cloud:')).toBeTruthy();
      expect(screen.queryByRole('status')).toBeNull();
    });
  }

  it('cloud: a device ended in the cloud says «nicht mehr verbunden» and offers «Neu verbinden»', async () => {
    const s = scenario('main');
    s.cloudStatus = {
      state: 'revoked',
      origin: 'https://muster.wirdrei.cloud',
      reason: 'Dieser Rechner ist nicht mehr verbunden. Jemand hat ihn in der Cloud getrennt.',
    };
    start(s);
    expect(await screen.findByText('Cloud: nicht mehr verbunden')).toBeTruthy();
    expect(screen.getByText(/Jemand hat ihn in der Cloud getrennt/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Trennen' })).toBeNull();
    await fireEvent.click(screen.getByRole('button', { name: 'Neu verbinden' }));
    expect((screen.getByLabelText('Adresse deiner Cloud:') as HTMLInputElement).value).toBe(
      'https://muster.wirdrei.cloud',
    );
  });

  it('cloud: «Trennen» without the cloud says what stays there', async () => {
    const s = scenario('connected');
    s.disconnectNote = 'Die Cloud war nicht erreichbar. Auf diesem Rechner ist die Verbindung trotzdem vergessen.';
    start(s);
    await fireEvent.click(await screen.findByRole('button', { name: 'Trennen' }));
    expect(await screen.findByText('Cloud: nicht verbunden')).toBeTruthy();
    expect(screen.getByText(/trotzdem vergessen/)).toBeTruthy();
  });

  it('an expired code says so', async () => {
    const s = scenario('main');
    s.polls = [{ state: 'expired' }];
    const backend = start(s);
    await viaCode(backend);
    expect((await screen.findByRole('alert')).textContent).toContain('abgelaufen');
  });

  it('a note from the first start shows once', async () => {
    const s = scenario('main');
    s.note = 'Das Programm w3d liegt jetzt in /Users/anna/.icm/bin.';
    start(s);
    expect(await screen.findByText(/liegt jetzt in/)).toBeTruthy();
  });

  it('asks the cloud on open and on «Neu prüfen», not after connecting', async () => {
    const backend = start(scenario('main'));
    await screen.findByText('Cloud: nicht verbunden');
    expect(backend.names().filter((n) => n === 'cloud_status')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: 'Verbinden' }));
    await fireEvent.input(screen.getByLabelText('Adresse deiner Cloud:'), {
      target: { value: 'https://muster.wirdrei.cloud' },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Verbinden' }));
    expect(await screen.findByText('Cloud: verbunden mit https://muster.wirdrei.cloud')).toBeTruthy();
    expect(backend.names().filter((n) => n === 'cloud_status')).toHaveLength(1);
    await fireEvent.click(screen.getByRole('button', { name: 'Neu prüfen' }));
    await waitFor(() => expect(backend.names().filter((n) => n === 'cloud_status')).toHaveLength(2));
  });

  it('an expired sign-in at the cloud offers «Neu verbinden» with the address', async () => {
    const s = scenario('main');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudStatus = {
      state: 'expired',
      origin: 'https://muster.wirdrei.cloud',
      reason: 'Die Anmeldung ist abgelaufen. Verbinde den Rechner neu.',
    };
    start(s);
    expect(await screen.findByText('Cloud: Anmeldung abgelaufen')).toBeTruthy();
    expect(screen.queryByText(/Cloud: verbunden/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Trennen' })).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Neu verbinden' }));
    const field = screen.getByLabelText('Adresse deiner Cloud:') as HTMLInputElement;
    expect(field.value).toBe('https://muster.wirdrei.cloud');
    expect(screen.getByRole('button', { name: 'Neu verbinden' })).toBeTruthy();
  });

  it('a cloud out of reach shows so, without «Verbinden»', async () => {
    const s = scenario('main');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudStatus = { state: 'unreachable', origin: 'https://muster.wirdrei.cloud', reason: 'keine Verbindung' };
    start(s);
    expect(await screen.findByText(/gerade nicht erreichbar/)).toBeTruthy();
    expect(screen.getByText('keine Verbindung')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Verbinden' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Trennen' })).toBeTruthy();
  });
});

describe('the first screen with a cloud', () => {
  it('connected: shows the cloud and its ICMs, no second «Verbinden»', async () => {
    const s = scenario('first');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudIcms = cloudList();
    start(s);
    expect(await screen.findByText('Verbunden mit https://muster.wirdrei.cloud.')).toBeTruthy();
    expect(await screen.findByRole('listitem', { name: 'Muster Bau' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Mit der Cloud verbinden' })).toBeNull();
  });

  it('expired: says so and offers «Neu verbinden» with the address', async () => {
    const s = scenario('first');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudStatus = { state: 'expired', origin: 'https://muster.wirdrei.cloud', reason: 'abgelaufen' };
    start(s);
    expect(await screen.findByText(/ist abgelaufen/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Neu verbinden' })).toBeTruthy();
    expect((screen.getByLabelText('Adresse deiner Cloud:') as HTMLInputElement).value).toBe(
      'https://muster.wirdrei.cloud',
    );
  });

  it('unreachable: says so, no connect form', async () => {
    const s = scenario('first');
    s.cloud = 'https://muster.wirdrei.cloud';
    s.cloudStatus = { state: 'unreachable', origin: 'https://muster.wirdrei.cloud', reason: 'kein Netz' };
    start(s);
    expect(await screen.findByText(/gerade nicht erreichbar/)).toBeTruthy();
    expect(screen.queryByLabelText('Adresse deiner Cloud:')).toBeNull();
  });
});

describe('fixes of the final review', () => {

  it('a browser sign-in shows the last line it printed', async () => {
    const backend = start(scenario('main'));
    backend.holdBrowserLogin = true;
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Outlook', 'Anmelden');
    await within(row('Outlook')).findByText('Wartet auf die Anmeldung im Browser …');
    backend.emitLine('m365', 'Öffne https://microsoft.com/devicelogin');
    backend.emitLine('m365', 'Code: ABCD-1234');
    expect(await within(row('Outlook')).findByText('Code: ABCD-1234')).toBeTruthy();
    expect(row('Outlook').textContent).not.toContain('devicelogin');
    backend.emitLine('bexio', 'nicht für diese Zeile');
    expect(screen.queryByText('nicht für diese Zeile')).toBeNull();
    backend.finishLogin();
    await waitFor(() => expect(row('Outlook').textContent).not.toContain('ABCD-1234'));
  });

  it('a second sign-in in the browser is refused with a sentence, the first can still be cancelled', async () => {
    const s = scenario('main');
    s.tools = everyState().map((t): ToolStatus => (t.id === 'bexio' ? { ...t, auth: { state: 'signed_out' } } : t));
    const backend = start(s);
    backend.holdBrowserLogin = true;
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Outlook', 'Anmelden');
    await within(row('Outlook')).findByText('Wartet auf die Anmeldung im Browser …');
    await press('bexio', 'Anmelden');
    expect((await within(row('bexio')).findByRole('alert')).textContent).toContain(
      'Es läuft schon eine Anmeldung im Browser',
    );
    expect(buttonsOf('bexio')).toEqual(['Anmelden']);
    await press('Outlook', 'Abbrechen');
    expect((await within(row('Outlook')).findByRole('alert')).textContent).toContain('abgebrochen');
    expect(buttonsOf('Outlook')).toEqual(['Aktualisieren', 'Anmelden']);
  });

  it('«Neu prüfen» and «Anderen Ordner wählen» wait while a row works', async () => {
    const backend = start(scenario('main'));
    backend.holdBrowserLogin = true;
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Outlook', 'Anmelden');
    await within(row('Outlook')).findByText('Wartet auf die Anmeldung im Browser …');
    const recheck = screen.getByRole('button', { name: 'Neu prüfen' }) as HTMLButtonElement;
    const folder = screen.getByRole('button', { name: 'Anderen Ordner wählen' }) as HTMLButtonElement;
    expect(recheck.disabled).toBe(true);
    expect(folder.disabled).toBe(true);
    await fireEvent.click(recheck);
    expect(backend.names().filter((n) => n === 'status')).toHaveLength(1);
    expect(row('Outlook').textContent).toContain('Wartet auf die Anmeldung');
    backend.finishLogin();
    await waitFor(() => expect(recheck.disabled).toBe(false));
  });

  it('rows show busy during «Alle aktualisieren»', async () => {
    const backend = start(scenario('main'));
    backend.hold('update_all');
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await fireEvent.click(screen.getByRole('button', { name: 'Alle aktualisieren' }));
    expect(await within(row('Outlook')).findByText('Wird aktualisiert …')).toBeTruthy();
    expect(within(row('Meta Ads')).getByText('Wird aktualisiert …')).toBeTruthy();
    expect(buttonsOf('Outlook')).toEqual([]);
    backend.open('update_all');
    await waitFor(() => expect(whole('Outlook')).toContain('aktuell'));
    expect(within(row('Outlook')).queryByText('Wird aktualisiert …')).toBeNull();
  });

  it('the tools show before the cloud answers', async () => {
    const backend = new FakeBackend(scenario('main'));
    backend.hold('cloud_status');
    render(App, { backend, sleep: now });
    expect(await screen.findByRole('heading', { name: /Muster Bau/ })).toBeTruthy();
    expect(screen.getByText('Cloud: wird geprüft …')).toBeTruthy();
    backend.open('cloud_status');
    expect(await screen.findByText('Cloud: nicht verbunden')).toBeTruthy();
  });

  it('cancel stops the poll', async () => {
    const backend = new FakeBackend({ ...scenario('main'), polls: [{ state: 'waiting', interval: 1 }] });
    let wake!: () => void;
    render(App, { backend, sleep: () => new Promise<void>((r) => (wake = r)) });
    await viaCode(backend);
    await screen.findByText('WXYZ-2345');
    await fireEvent.click(screen.getByRole('button', { name: 'Abbrechen' }));
    wake();
    await new Promise((r) => setTimeout(r, 0));
    expect(backend.names()).not.toContain('cloud_poll');
  });

  it('the poll stops when the form goes away', async () => {
    const backend = new FakeBackend({ ...scenario('main'), polls: [{ state: 'waiting', interval: 1 }] });
    let wake!: () => void;
    render(App, { backend, sleep: () => new Promise<void>((r) => (wake = r)) });
    await viaCode(backend);
    await screen.findByText('WXYZ-2345');
    cleanup();
    wake();
    await new Promise((r) => setTimeout(r, 0));
    expect(backend.names()).not.toContain('cloud_poll');
  });

  it('a cancel while a confirmation arrives ends connected', async () => {
    const backend = start(scenario('main'));
    backend.holdPoll = true;
    await viaCode(backend);
    await screen.findByText('WXYZ-2345');
    await waitFor(() => expect(backend.names()).toContain('cloud_poll'));
    await fireEvent.click(screen.getByRole('button', { name: 'Abbrechen' }));
    backend.finishPoll();
    expect(await screen.findByText('Cloud: verbunden mit https://muster.wirdrei.cloud')).toBeTruthy();
  });

  it('the code screen opens the browser and copies the code', async () => {
    const backend = new FakeBackend({ ...scenario('main'), polls: [{ state: 'waiting', interval: 1 }] });
    render(App, { backend, sleep: () => new Promise<void>(() => {}) });
    await viaCode(backend);
    await fireEvent.click(await screen.findByRole('button', { name: 'Im Browser öffnen' }));
    expect(backend.names()).toContain('open_verify_url');
    expect(screen.getByRole('button', { name: 'Code kopieren' })).toBeTruthy();
  });

  it('an address without https:// goes to the core as typed', async () => {
    const backend = start(scenario('main'));
    await fireEvent.click(await screen.findByRole('button', { name: 'Verbinden' }));
    const field = screen.getByLabelText('Adresse deiner Cloud:') as HTMLInputElement;
    expect(field.type).toBe('text');
    await fireEvent.input(field, { target: { value: 'muster.wirdrei.cloud' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Verbinden' }));
    expect(await screen.findByText('Cloud: verbunden mit https://muster.wirdrei.cloud')).toBeTruthy();
    expect(backend.calls.find((c) => c.name === 'cloud_browser_start')?.args).toEqual(['muster.wirdrei.cloud']);
  });

  it('an empty key says so and sends nothing', async () => {
    const backend = start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Klaviyo', 'Anmelden');
    const field = within(row('Klaviyo')).getByLabelText('API-Schlüssel') as HTMLInputElement;
    await fireEvent.submit(field.closest('form')!);
    expect((await within(row('Klaviyo')).findByRole('alert')).textContent).toContain('ist leer');
    expect(backend.names()).not.toContain('login');
  });

  it('the note of the first start can be dismissed', async () => {
    const s = scenario('main');
    s.note = 'Das Programm w3d liegt jetzt in /Users/anna/.icm/bin.';
    start(s);
    await screen.findByText(/liegt jetzt in/);
    await fireEvent.click(screen.getByRole('button', { name: 'Ausblenden' }));
    expect(screen.queryByText(/liegt jetzt in/)).toBeNull();
  });

  it('focus moves to the busy text and back to the row', async () => {
    const backend = start(scenario('main'));
    backend.holdBrowserLogin = true;
    await screen.findByRole('heading', { name: /Muster Bau/ });
    await press('Outlook', 'Anmelden');
    const busy = await within(row('Outlook')).findByText('Wartet auf die Anmeldung im Browser …');
    await waitFor(() => expect(document.activeElement).toBe(busy));
    backend.finishLogin();
    await waitFor(() => expect((document.activeElement as HTMLElement).tagName).toBe('BUTTON'));
    expect(row('Outlook').contains(document.activeElement)).toBe(true);
  });
});

describe('the order of the list', () => {
  const visibleActions = (title: string) =>
    within(row(title))
      .queryAllByRole('button')
      .filter((b) => !b.hasAttribute('aria-expanded'))
      .map((b) => b.textContent!.trim());

  it('a row shows at most one action, the next step', async () => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    const shown = Object.fromEntries(everyState().map((t) => [t.title, visibleActions(t.title)]));
    expect(shown).toEqual({
      bexio: [],
      Outlook: ['Aktualisieren'],
      'Twenty CRM': ['Installieren'],
      Klaviyo: ['Anmelden'],
      'Google Ads': [],
      'Meta Ads': ['Aktualisieren'],
      'Mail und Kalender': [],
      board: [],
    });
  });

  it('a tool in order is one calm line with one sign and no button', async () => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(row('bexio').querySelectorAll('svg.mark')).toHaveLength(1);
    expect(row('bexio').textContent).toContain('aktuell, angemeldet');
    expect(visibleActions('bexio')).toEqual([]);
  });

  it('only what differs shows; the rest waits in the details', async () => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(row('Meta Ads').textContent).toContain('Update auf 0.1.2');
    expect(row('Meta Ads').textContent).not.toContain('angemeldet');
    open('Meta Ads');
    expect(row('Meta Ads').textContent).toContain('angemeldet');
  });

  it('the details open and close with a button that says so, and hold the rare actions', async () => {
    const backend = start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    const toggle = within(row('bexio')).getByRole('button', { name: 'Mehr zu bexio' });
    expect(toggle.tagName).toBe('BUTTON');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(within(row('bexio')).queryByRole('button', { name: 'Abmelden' })).toBeNull();
    await fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(document.getElementById(toggle.getAttribute('aria-controls')!)).toBeTruthy();
    await fireEvent.click(within(row('bexio')).getByRole('button', { name: 'Abmelden' }));
    await waitFor(() => expect(backend.names()).toContain('logout'));
    await fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
  });

  it('a row with nothing more has no button to open it', async () => {
    const s = scenario('main');
    s.tools = everyState().map((t): ToolStatus => (t.id === 'icm-pim' ? { ...t, hints: [] } : t));
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(within(row('Mail und Kalender')).queryAllByRole('button')).toEqual([]);
  });

  it('tools that need you come first, under their own heading', async () => {
    start(scenario('main'));
    await screen.findByRole('heading', { name: /Muster Bau/ });
    const groups = screen.getAllByRole('list').map((list) => ({
      title: list.parentElement!.querySelector('h2')!.textContent,
      tools: within(list)
        .getAllByRole('listitem')
        .map((li) => li.getAttribute('aria-label')),
    }));
    expect(groups).toEqual([
      { title: 'Zu tun', tools: ['Outlook', 'Twenty CRM', 'Klaviyo', 'Meta Ads', 'board'] },
      { title: 'In Ordnung', tools: ['bexio', 'Google Ads', 'Mail und Kalender'] },
    ]);
  });

  it('a row keeps its place while you work in it', async () => {
    const s = scenario('main');
    s.failures = {};
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    const before = screen.getAllByRole('listitem').map((li) => li.getAttribute('aria-label'));
    await press('Meta Ads', 'Aktualisieren');
    await waitFor(() => expect(row('Meta Ads').textContent).toContain('aktuell, angemeldet'));
    expect(screen.getAllByRole('listitem').map((li) => li.getAttribute('aria-label'))).toEqual(before);
  });

  it('with nothing to do there is one group and no main action', async () => {
    const s = scenario('main');
    s.tools = everyState().filter((t) => ['bexio', 'googleads'].includes(t.id));
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent)).toEqual(['In Ordnung']);
    expect(screen.queryByRole('button', { name: 'Alle aktualisieren' })).toBeNull();
  });
});

describe('the old ICM folder', () => {
  it('a copy there newer than the target gets no «Nach ~/.icm/bin holen»', async () => {
    const s = scenario('main');
    s.tools = everyState().map((t): ToolStatus =>
      t.id === 'klaviyo' && t.install.state === 'elsewhere'
        ? { ...t, install: { ...t.install, version: '0.4.0' }, target: '0.3.0' }
        : t,
    );
    start(s);
    await screen.findByRole('heading', { name: /Muster Bau/ });
    expect(buttonsOf('Klaviyo')).toEqual(['Anmelden']);
  });
});
