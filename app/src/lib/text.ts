// How a state reads in the window and which buttons a row has (section 8 of
// the spec). Only words and buttons; what a button does is the core's.
import type { CloudStatus, ToolStatus } from './types';

export type Tone = 'good' | 'wait' | 'off' | 'bad';

export interface Shown {
  version: string;
  text: string;
  tone: Tone;
  /** A second line: where the program lies, or why it is unreadable. */
  detail: string | null;
}

export function installShown(tool: ToolStatus): Shown {
  const i = tool.install;
  switch (i.state) {
    case 'missing':
      return { version: '', text: 'nicht installiert', tone: 'off', detail: null };
    case 'installed':
      return { version: i.version, text: 'aktuell', tone: 'good', detail: null };
    case 'update_available':
      return {
        version: i.version,
        text: tool.target ? `Update auf ${tool.target}` : 'Update wartet',
        tone: 'wait',
        detail: null,
      };
    case 'elsewhere':
      return {
        version: i.version,
        text: 'funktioniert (alter Ordner der Workspaces)',
        tone: 'good',
        detail: `Liegt in ${i.path} und funktioniert dort. «Nach ~/.icm/bin holen» legt eine Kopie nach ~/.icm/bin, der alte Ordner bleibt, wie er ist.`,
      };
    case 'newer_than_pinned':
      return {
        version: i.version,
        text: tool.target ? `neuer als die geprüfte Version ${tool.target}` : 'neuer als die geprüfte Version',
        tone: 'good',
        detail: null,
      };
    case 'managed_by_icm':
      return { version: '', text: 'vom Workspace mitgebracht', tone: 'good', detail: null };
    case 'unreadable':
      return { version: '', text: 'nicht lesbar', tone: 'bad', detail: i.reason };
  }
}

/** Whether the program is there, so its sign-in matters. */
export function isPresent(tool: ToolStatus): boolean {
  return ['installed', 'update_available', 'elsewhere', 'newer_than_pinned'].includes(
    tool.install.state,
  );
}

export function authShown(tool: ToolStatus): { text: string; tone: Tone; detail: string | null } | null {
  if (!isPresent(tool)) return null;
  const a = tool.auth;
  switch (a.state) {
    case 'signed_in':
      return { text: 'angemeldet', tone: 'good', detail: null };
    case 'signed_out':
      return { text: 'nicht angemeldet', tone: 'wait', detail: null };
    case 'not_needed':
      return null;
    case 'unknown':
      return {
        text: 'Anmeldung unbekannt',
        tone: 'bad',
        detail: `Die Anmeldung liess sich nicht prüfen. ${a.reason}`,
      };
  }
}

export type Action = 'install' | 'update' | 'login' | 'logout';

/** What runs in a row right now; `browser` waits for a sign-in in the browser. */
export type Busy = Action | 'browser' | null;

export const actionLabel: Record<Action, string> = {
  install: 'Installieren',
  update: 'Aktualisieren',
  login: 'Anmelden',
  logout: 'Abmelden',
};

/** The word on a button; a program in the old ICM folder is fetched, not installed. */
export function buttonLabel(tool: ToolStatus, action: Action): string {
  if (action === 'install' && tool.install.state === 'elsewhere') return 'Nach ~/.icm/bin holen';
  return actionLabel[action];
}

/** Whether version `a` is newer than `b` (major.minor.patch; a pre-release
 * counts as older than its release). */
export function newer(a: string, b: string): boolean {
  const parse = (v: string) => {
    const [core, pre] = v.replace(/^v/, '').split(/[-+]/, 2);
    return { nums: core.split('.').map((n) => Number(n) || 0), pre: pre !== undefined };
  };
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 3; i++) {
    const d = (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
    if (d !== 0) return d > 0;
  }
  return !x.pre && y.pre;
}

/** Exactly the buttons of a row. */
export function actions(tool: ToolStatus): Action[] {
  const out: Action[] = [];
  const state = tool.install.state;
  if (state === 'missing') out.push('install');
  // The core puts no older copy in front of a newer one in the old ICM folder.
  if (state === 'elsewhere' && !(tool.target && newer(tool.install.version, tool.target))) {
    out.push('install');
  }
  if (state === 'update_available') out.push('update');
  if (isPresent(tool) && tool.login.kind !== 'nothing') {
    if (tool.auth.state === 'signed_in') out.push('logout');
    else if (tool.auth.state !== 'not_needed') out.push('login');
  }
  return out;
}

/** «Alle aktualisieren» shows from two waiting updates on; which tool waits
 * is the core's answer (`update_waits`). */
export function waitingUpdates(tools: ToolStatus[]): number {
  return tools.filter((t) => t.update_waits).length;
}

export interface StateItem {
  text: string;
  tone: Tone;
}

/** What a row says about its tool. A tool that is in order reads as one calm
 * line; otherwise only what differs shows, the rest waits in the details. */
export function summary(tool: ToolStatus): { calm: boolean; shown: StateItem[]; hidden: StateItem[] } {
  const install = installShown(tool);
  const auth = authShown(tool);
  const all: StateItem[] = [{ text: install.text, tone: install.tone }];
  if (auth) all.push({ text: auth.text, tone: auth.tone });
  const differs = all.filter((item) => item.tone !== 'good');
  if (differs.length === 0) return { calm: true, shown: all, hidden: [] };
  return { calm: false, shown: differs, hidden: all.filter((item) => item.tone === 'good') };
}

/** The one action a row shows: the next step that brings the tool in order.
 * Signing out and fetching a working copy from the old folder are rare and
 * wait in the details. */
export function primaryAction(tool: ToolStatus): Action | null {
  return (
    actions(tool).find(
      (action) => action !== 'logout' && !(action === 'install' && tool.install.state === 'elsewhere'),
    ) ?? null
  );
}

/** The actions of a row beside its primary one, shown in the details. */
export function moreActions(tool: ToolStatus): Action[] {
  const primary = primaryAction(tool);
  return actions(tool).filter((action) => action !== primary);
}

/** Whether a tool needs the person: something to do or something not in order. */
export function needsYou(tool: ToolStatus): boolean {
  return primaryAction(tool) !== null || !summary(tool).calm;
}

/** As whom and as which machine a connected cloud knows this one, in one
 * sentence; `null` when the cloud names nobody (a connection by code). */
export function cloudWho(cloud: Extract<CloudStatus, { state: 'connected' }>): string | null {
  const { person, device } = cloud;
  if (!person) return null;
  const as = `Als ${person.name} (${person.email})`;
  return device ? `${as}, dieser Rechner heisst dort «${device.name}».` : `${as}.`;
}
