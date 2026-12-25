// A backend without core, for the tests and the pictures of the screens. It
// answers from a list of tools and records every call.
import type { Backend } from './backend';
import type {
  AuthDone,
  BrowserStart,
  CloudIcms,
  CloudStatus,
  DeviceStart,
  Disconnected,
  Done,
  FetchLine,
  IcmInfo,
  ItemView,
  LoginLine,
  Poll,
  Status,
  ToolStatus,
} from './types';

export interface Scenario {
  icm: IcmInfo | null;
  cloud: string | null;
  /** What `cloud_status` answers; without it, connected when `cloud` is set. */
  cloudStatus?: CloudStatus;
  tools: ToolStatus[];
  /** Command name and tool id to the sentence it fails with. */
  failures?: Record<string, string>;
  cloudIcms?: CloudIcms;
  /** What `cloud_poll` answers, one after another; the last one repeats. */
  polls?: Poll[];
  /** Whether the browser opens for the sign-in; without it, it does. */
  browserOpens?: boolean;
  /** What the cloud says after the confirmation in the browser; without it,
   * Anna on her MacBook. */
  signIn?: CloudStatus;
  /** The sentence `cloud_disconnect` gives when the cloud could not end the device. */
  disconnectNote?: string;
  note?: string | null;
  /** A folder the dialog returns; `null` when the person closes it. */
  folder?: IcmInfo | null;
  /** The place the dialog of «Holen» returns; `null` when the person closes
   * it. Without it, `/Users/anna/Dokumente`. */
  fetchPlace?: string | null;
  /** The ICM of the cloud has no `icm.toml`. */
  fetchedWithoutManifest?: boolean;
}

export interface Call {
  name: string;
  args: unknown[];
}

const err = (message: string, code = 'failed') => ({ code, message });

/** The sentence of the core (`auth::BROWSER_BUSY`) for a second sign-in in the browser. */
export const BROWSER_BUSY =
  'Es läuft schon eine Anmeldung im Browser. Schliess sie ab oder brich sie ab, dann starte die nächste.';

/** The hint of the core (`manifest::NO_MANIFEST`) for an ICM without `icm.toml`. */
export const NO_MANIFEST = 'Dieser Workspace nennt keine Werkzeuge: Im Ordner liegt keine icm.toml.';

/** The hint of the core (`cloud.rs`) when a machine connected by code asks for the list. */
export const CODE_HINT =
  'Dieser Rechner ist mit einem Code verbunden. So zeigt die Cloud ihm die Liste der Workspaces nicht. Verbinde ihn im Browser neu, dann erscheint sie hier. Oder wähle den Ordner deines Workspace auf diesem Rechner.';

/** The sentences of the core (`cloud.rs`) for a sign-in in the browser that
 * fails, with the names of the samples. */
export const SIGN_IN_FAILURES: Record<string, string> = {
  'Zeit abgelaufen': 'Die Zeit ist abgelaufen: Aus dem Browser kam keine Bestätigung. Verbinde noch einmal.',
  abgelehnt:
    'Die Cloud hat die Anmeldung abgelehnt. Vielleicht hat die Bestätigung zu lange gedauert oder der Browser ist inzwischen abgemeldet. Verbinde noch einmal.',
  'kein Port':
    'Die App konnte auf diesem Rechner keinen Port für die Rückmeldung aus dem Browser öffnen (Address already in use). Versuche es noch einmal oder verbinde mit Code.',
};

/** Anna on her MacBook, as `GET /api/me` names them after a sign-in in the browser. */
export const connectedAsAnna = (origin = 'https://muster.wirdrei.cloud'): CloudStatus => ({
  state: 'connected',
  origin,
  credential: 'app',
  person: { name: 'Anna Muster', email: 'anna@muster.ch' },
  device: { id: 'dev_1', name: 'Annas-MacBook-Pro', kind: 'desktop' },
});

/** The sentences of the core (`fetch.rs`) for a fetch that fails, with the
 * names of the samples. */
export const FETCH_FAILURES: Record<string, string> = {
  'git fehlt':
    'Auf diesem Rechner fehlt git. Die App holt einen Workspace mit git. Installiere es (auf dem Mac mit den Entwicklerwerkzeugen von Apple, unter Windows von git-scm.com) und hol den Workspace dann noch einmal.',
  'Anmeldung beim git-Server':
    'Die Anmeldung bei git.muster.ch hat nicht geklappt oder wurde abgelehnt. Melde dich bei git.muster.ch mit git an, etwa über den Browser oder deinen Schlüssel, und hol «Muster Bau» dann noch einmal.',
  'Ordner nicht leer':
    'Der Ordner /Users/anna/Dokumente/muster-bau ist nicht leer. Wähle einen leeren oder neuen Ordner, dann bleibt alles, was schon dort liegt, unberührt.',
  'kein Zugang':
    'Du hast keinen Zugang zu «Muster Bau» auf git.muster.ch. Bitte die Person, die eure Cloud verwaltet, dir dort Zugang zu geben.',
};

/** The folder name the core gives an ICM (`fetch::folder_name`), for the samples. */
const folderName = (name: string) =>
  name
    .toLowerCase()
    .replace(/ä/g, 'ae')
    .replace(/ö/g, 'oe')
    .replace(/ü/g, 'ue')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '') || 'icm';

export class FakeBackend implements Backend {
  calls: Call[] = [];
  /** Keys that reached `login`, to check they went to the core and nowhere else. */
  keys: string[] = [];
  /** Hold `login` for a browser until `finishLogin` is called. */
  holdBrowserLogin = false;
  private release: { resolve: () => void; reject: (e: unknown) => void } | null = null;
  private polls: Poll[];
  private lineHandlers: ((line: LoginLine) => void)[] = [];
  private fetchHandlers: ((line: FetchLine) => void)[] = [];
  private cancelFetching: (() => void) | null = null;
  private gates = new Map<string, { promise: Promise<void>; open: () => void }>();
  private cancelSignIn: (() => void) | null = null;
  /** Hold `cloud_poll` until `finishPoll` is called. */
  holdPoll = false;
  private releasePoll: (() => void) | null = null;

  constructor(public scenario: Scenario) {
    this.polls = [
      ...(scenario.polls ?? [{ state: 'connected', origin: 'https://muster.wirdrei.cloud', credential: 'runner' }]),
    ];
  }

  /** Holds the command `name` (`update_all`, `cloud_status`) until `open(name)`. */
  hold(name: string) {
    let open!: () => void;
    const promise = new Promise<void>((r) => (open = r));
    this.gates.set(name, { promise, open });
  }

  open(name: string) {
    this.gates.get(name)?.open();
    this.gates.delete(name);
  }

  private async gate(name: string) {
    const gate = this.gates.get(name);
    if (gate) await gate.promise;
  }

  private record(name: string, ...args: unknown[]) {
    this.calls.push({ name, args });
  }

  private fail(name: string, id = ''): void {
    const message = this.scenario.failures?.[id ? `${name}:${id}` : name];
    if (message) throw err(message);
  }

  private tool(id: string): ToolStatus {
    const tool = this.scenario.tools.find((t) => t.id === id);
    if (!tool) throw err(`Der Workspace kennt kein Werkzeug «${id}».`, 'unknown_tool');
    return tool;
  }

  private replace(next: ToolStatus): ToolStatus {
    this.scenario.tools = this.scenario.tools.map((t) => (t.id === next.id ? next : t));
    return next;
  }

  async status(): Promise<Status> {
    this.record('status');
    this.fail('status');
    if (!this.scenario.icm) {
      throw err('Es ist kein Workspace gewählt. Wähle einen mit: w3d workspace use <ordner>', 'no_icm');
    }
    // Like the core: without a manifest there are no tools, and one hint.
    const bare = this.scenario.icm.manifest === null;
    return {
      icm: this.scenario.icm,
      cloud: this.scenario.cloud,
      tools: bare ? [] : structuredClone(this.scenario.tools),
      hints: bare ? [{ code: 'no_manifest', message: NO_MANIFEST }] : [],
    };
  }

  async chooseFolder(): Promise<IcmInfo | null> {
    this.record('choose_folder');
    this.fail('choose_folder');
    const folder = this.scenario.folder === undefined ? null : this.scenario.folder;
    if (folder) this.scenario.icm = folder;
    return folder;
  }

  private installed(id: string, verb: string): Done {
    const tool = this.tool(id);
    const version = tool.target ?? '0.1.0';
    const next = this.replace({
      ...tool,
      install: { state: 'installed', version, path: `~/.icm/bin/${id}` },
      update_waits: false,
    });
    return { message: `${tool.title} ${version} ist ${verb}.`, hints: [], status: structuredClone(next) };
  }

  async install(id: string): Promise<Done> {
    this.record('install', id);
    this.fail('install', id);
    return this.installed(id, 'installiert');
  }

  async update(id: string): Promise<Done> {
    this.record('update', id);
    this.fail('update', id);
    return this.installed(id, 'aktualisiert');
  }

  async updateAll(): Promise<ItemView[]> {
    this.record('update_all');
    await this.gate('update_all');
    return this.scenario.tools
      .filter((t) => t.update_waits)
      .map((t) => {
        const message = this.scenario.failures?.[`update:${t.id}`];
        if (message) return { id: t.id, done: null, error: message };
        return { id: t.id, done: this.installed(t.id, 'aktualisiert'), error: null };
      });
  }

  async login(id: string, key: string | null): Promise<AuthDone> {
    this.record('login', id, key === null ? null : '(key)');
    if (key !== null) this.keys.push(key);
    if (key === null && this.release) {
      // Like the core: one sign-in in the browser at a time.
      throw err(BROWSER_BUSY);
    }
    if (this.holdBrowserLogin && key === null) {
      await new Promise<void>((resolve, reject) => (this.release = { resolve, reject }));
    }
    this.fail('login', id);
    const next = this.replace({ ...this.tool(id), auth: { state: 'signed_in' } });
    return { output: '', status: structuredClone(next) };
  }

  /** A line the running sign-in prints, as the event `login_line`. */
  emitLine(id: string, line: string) {
    for (const handler of this.lineHandlers) handler({ id, line });
  }

  async onLoginLine(handler: (line: LoginLine) => void): Promise<() => void> {
    this.lineHandlers.push(handler);
    return () => {
      this.lineHandlers = this.lineHandlers.filter((h) => h !== handler);
    };
  }

  /** Lets a held browser sign-in finish. */
  finishLogin() {
    this.release?.resolve();
    this.release = null;
  }

  /** Like the core: the running sign-in ends with its sentence in its row. */
  async cancelLogin(): Promise<void> {
    this.record('cancel_login');
    this.release?.reject(err('Die Anmeldung wurde abgebrochen.'));
    this.release = null;
  }

  async logout(id: string): Promise<AuthDone> {
    this.record('logout', id);
    this.fail('logout', id);
    const next = this.replace({ ...this.tool(id), auth: { state: 'signed_out' } });
    return { output: '', status: structuredClone(next) };
  }

  private origin(address: string): string {
    // Like the core: an address without scheme means https.
    const trimmed = address.trim().replace(/\/$/, '');
    return trimmed.includes('://') ? trimmed : `https://${trimmed}`;
  }

  async cloudBrowserStart(address: string): Promise<BrowserStart> {
    this.record('cloud_browser_start', address);
    this.fail('cloud_browser_start');
    const origin = this.origin(address);
    const opens = this.scenario.browserOpens ?? true;
    return {
      origin,
      port: 51234,
      manual_url: opens
        ? null
        : `${origin}/connect/device?port=51234&state=Zf3kq9Lw0aR7mXcT2vB8nY4pE6sH1jU5oK3iG9dQ0xA&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&name=Annas-MacBook-Pro`,
    };
  }

  /** Waits like the core until the person confirms; `hold('cloud_browser_wait')`
   * keeps it waiting until `open` or a cancel. */
  async cloudBrowserWait(): Promise<CloudStatus> {
    this.record('cloud_browser_wait');
    let cancelled = false;
    this.cancelSignIn = () => {
      cancelled = true;
      this.open('cloud_browser_wait');
    };
    await this.gate('cloud_browser_wait');
    this.cancelSignIn = null;
    if (cancelled) throw err('Die Verbindung im Browser ist abgebrochen.');
    this.fail('cloud_browser_wait');
    const last = this.calls.filter((c) => c.name === 'cloud_browser_start').pop();
    const status = this.scenario.signIn ?? connectedAsAnna(this.origin(String(last?.args[0] ?? '')));
    if (status.state === 'connected') {
      this.scenario.cloud = status.origin;
      this.scenario.cloudStatus = structuredClone(status);
    }
    return structuredClone(status);
  }

  /** Like the core: the waiting sign-in ends with «abgebrochen». */
  async cancelCloudBrowser(): Promise<void> {
    this.record('cancel_cloud_browser');
    this.cancelSignIn?.();
  }

  async cloudConnect(address: string): Promise<DeviceStart> {
    this.record('cloud_connect', address);
    this.fail('cloud_connect');
    const origin = this.origin(address);
    return {
      origin,
      user_code: 'WXYZ-2345',
      verify_url: `${origin}/connect/device`,
      expires_in: 600,
      interval: 5,
    };
  }

  async cloudPoll(): Promise<Poll> {
    this.record('cloud_poll');
    if (this.holdPoll) await new Promise<void>((resolve) => (this.releasePoll = resolve));
    const next = this.polls.length > 1 ? this.polls.shift()! : this.polls[0];
    if (next.state === 'connected') {
      this.scenario.cloud = next.origin;
      this.scenario.cloudStatus = {
        state: 'connected',
        origin: next.origin,
        credential: next.credential,
        person: null,
        device: null,
      };
    }
    return next;
  }

  /** Lets a held `cloud_poll` answer. */
  finishPoll() {
    this.holdPoll = false;
    this.releasePoll?.();
    this.releasePoll = null;
  }

  async cloudStatus(): Promise<CloudStatus> {
    this.record('cloud_status');
    await this.gate('cloud_status');
    this.fail('cloud_status');
    if (this.scenario.cloudStatus) return structuredClone(this.scenario.cloudStatus);
    return this.scenario.cloud ? connectedAsAnna(this.scenario.cloud) : { state: 'not_connected' };
  }

  async cloudDisconnect(): Promise<Disconnected> {
    this.record('cloud_disconnect');
    this.scenario.cloud = null;
    this.scenario.cloudStatus = undefined;
    const note = this.scenario.disconnectNote ?? null;
    return { signed_out: note === null, note };
  }

  async cloudIcms(): Promise<CloudIcms> {
    this.record('cloud_icms');
    return this.scenario.cloudIcms ?? { icms: [], hints: [] };
  }

  async cloudFetch(id: string): Promise<IcmInfo | null> {
    this.record('cloud_fetch', id);
    const place = this.scenario.fetchPlace === undefined ? '/Users/anna/Dokumente' : this.scenario.fetchPlace;
    if (place === null) return null;
    let cancelled = false;
    this.cancelFetching = () => {
      cancelled = true;
      this.open('cloud_fetch');
    };
    await this.gate('cloud_fetch');
    this.cancelFetching = null;
    const icm = this.scenario.cloudIcms?.icms.find((i) => i.id === id || i.name === id);
    if (cancelled) {
      throw err(`Das Holen von «${icm?.name ?? id}» ist abgebrochen. Was git schon geholt hatte, ist wieder weg.`);
    }
    this.fail('cloud_fetch', id);
    if (!icm) throw err(`Die Cloud nennt keinen Workspace «${id}».`);
    const path = `${place}/${folderName(icm.name)}`;
    const info: IcmInfo = this.scenario.fetchedWithoutManifest
      ? { name: folderName(icm.name), version: null, path, manifest: null }
      : { name: icm.name, version: '1.0.0', path, manifest: `${path}/icm.toml` };
    this.scenario.icm = info;
    return structuredClone(info);
  }

  /** Like the core: the running fetch ends with «abgebrochen». */
  async cancelFetch(): Promise<void> {
    this.record('cancel_fetch');
    this.cancelFetching?.();
  }

  /** A line git prints while it fetches, as the event `fetch_line`. */
  emitFetchLine(id: string, line: string) {
    for (const handler of this.fetchHandlers) handler({ id, line });
  }

  async onFetchLine(handler: (line: FetchLine) => void): Promise<() => void> {
    this.fetchHandlers.push(handler);
    return () => {
      this.fetchHandlers = this.fetchHandlers.filter((h) => h !== handler);
    };
  }

  async openVerifyUrl(): Promise<void> {
    this.record('open_verify_url');
  }

  async setupNote(): Promise<string | null> {
    this.record('setup_note');
    const note = this.scenario.note ?? null;
    this.scenario.note = null;
    return note;
  }

  names(): string[] {
    return this.calls.map((c) => c.name);
  }
}

const icm: IcmInfo = {
  name: 'Muster Bau',
  version: '1.2.0',
  path: '/Users/anna/Dokumente/muster-bau',
  manifest: '/Users/anna/Dokumente/muster-bau/icm.toml',
};

const tool = (t: Partial<ToolStatus> & Pick<ToolStatus, 'id' | 'title'>): ToolStatus => ({
  description: '',
  install: { state: 'missing' },
  target: null,
  auth: { state: 'unknown', reason: 'Das Programm ist nicht installiert.' },
  login: { kind: 'browser' },
  update_waits: t.install?.state === 'update_available',
  hints: [],
  ...t,
});

/** Every state of `InstallState` and `AuthState` in one list. */
export function everyState(): ToolStatus[] {
  return [
    tool({
      id: 'bexio',
      title: 'bexio',
      description: 'Buchhaltung: Kontakte, Rechnungen, Belege',
      install: { state: 'installed', version: '0.1.0', path: '/Users/anna/.icm/bin/bexio' },
      target: '0.1.0',
      auth: { state: 'signed_in' },
    }),
    tool({
      id: 'm365',
      title: 'Outlook',
      description: 'Mail, Kalender, Kontakte',
      install: { state: 'update_available', version: '0.1.0', path: '/Users/anna/.icm/bin/m365' },
      target: '0.2.0',
      auth: { state: 'signed_out' },
    }),
    tool({
      id: 'twentycrm',
      title: 'Twenty CRM',
      description: 'Kunden und Kontakte',
      target: '0.1.0',
      login: { kind: 'key', field: 'API-Schlüssel' },
    }),
    tool({
      id: 'klaviyo',
      title: 'Klaviyo',
      description: 'Newsletter und Listen',
      install: {
        state: 'elsewhere',
        version: '0.3.0',
        path: '/Users/anna/Library/Application Support/icm/klaviyo',
      },
      target: '0.3.0',
      auth: { state: 'unknown', reason: 'Die Abfrage der Anmeldung gab kein JSON zurück.' },
      login: { kind: 'key', field: 'API-Schlüssel' },
    }),
    tool({
      id: 'googleads',
      title: 'Google Ads',
      description: 'Kampagnen und Kennzahlen',
      install: { state: 'newer_than_pinned', version: '0.5.0', path: '/Users/anna/.icm/bin/googleads' },
      target: '0.4.0',
      auth: { state: 'signed_in' },
    }),
    tool({
      id: 'metaads',
      title: 'Meta Ads',
      description: 'Werbung auf Facebook und Instagram',
      install: { state: 'update_available', version: '0.1.0', path: '/Users/anna/.icm/bin/metaads' },
      target: '0.1.2',
      auth: { state: 'signed_in' },
      login: { kind: 'key', field: 'Zugangstoken' },
    }),
    tool({
      id: 'icm-pim',
      title: 'Mail und Kalender',
      description: 'Mails und Termine bei Infomaniak',
      install: { state: 'managed_by_icm' },
      auth: { state: 'not_needed' },
      login: { kind: 'nothing' },
      hints: [{ code: 'icm_auth', message: 'Die Anmeldung prüft der Workspace selbst.' }],
    }),
    tool({
      id: 'board',
      title: 'board',
      install: {
        state: 'unreadable',
        reason: 'Es fehlt «bin», der Name des Programms.',
      },
      auth: { state: 'unknown', reason: 'Der Eintrag im Manifest ist nicht lesbar.' },
      login: { kind: 'nothing' },
    }),
  ];
}

export function scenario(name: string): Scenario {
  switch (name) {
    case 'first':
      return { icm: null, cloud: null, tools: [] };
    case 'connected':
      return { ...scenario('main'), cloud: 'https://muster.wirdrei.cloud' };
    case 'revoked':
      return {
        ...scenario('main'),
        cloudStatus: {
          state: 'revoked',
          origin: 'https://muster.wirdrei.cloud',
          reason:
            'Dieser Rechner ist nicht mehr verbunden. Jemand hat ihn in der Cloud getrennt. Verbinde ihn neu, wenn du ihn wieder brauchst.',
        },
      };
    case 'connected-code':
      // Connected by device code: the cloud names nobody and gives no list.
      return {
        ...scenario('main'),
        cloud: 'https://muster.wirdrei.cloud',
        cloudStatus: {
          state: 'connected',
          origin: 'https://muster.wirdrei.cloud',
          credential: 'runner',
          person: null,
          device: null,
        },
      };
    case 'waiting':
      return { ...scenario('main'), polls: [{ state: 'waiting', interval: 5 }] };
    case 'note':
      return {
        icm: structuredClone(icm),
        cloud: 'https://muster.wirdrei.cloud',
        tools: everyState().slice(0, 1),
        note: 'Das Programm w3d liegt jetzt in /Users/anna/.icm/bin.',
      };
    case 'browser':
      return scenario('main');
    case 'cloud-list':
      return {
        ...scenario('connected'),
        cloudIcms: {
          icms: [
            { id: 'icm_1', name: 'Muster Bau', remote_url: 'https://git.muster.ch/muster/muster-bau.git' },
            { id: 'icm_2', name: 'Muster Treuhand', remote_url: 'https://git.muster.ch/muster/treuhand.git' },
          ],
          hints: [],
        },
      };
    case 'main':
    default:
      return {
        icm: structuredClone(icm),
        cloud: null,
        tools: everyState(),
        failures: {
          'install:twentycrm':
            'Für diesen Rechner gibt es noch keine Version. Im Release v0.1.0 von wir-drei-digital/twenty-crm-cli fehlt eine Datei mit Prüfsumme für darwin arm64 (gesucht: twentycrm_0.1.0_darwin_arm64.tar.gz).',
        },
        cloudIcms: {
          icms: [],
          hints: [
            {
              code: 'cloud_icms',
              message: CODE_HINT,
            },
          ],
        },
      };
  }
}
