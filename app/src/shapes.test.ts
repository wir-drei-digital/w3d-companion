// The JSON of the core (`lib/core-shapes.json`, written by the Rust test
// `src-tauri/tests/shapes.rs`) against what the page expects (`lib/types.ts`):
// the same keys everywhere and the same tags (`state`, `kind`) in each union.
import { describe, expect, it } from 'vitest';
import core from './lib/core-shapes.json';
import type {
  AuthDone,
  AuthState,
  BrowserStart,
  CloudIcms,
  CloudStatus,
  CommandError,
  DeviceStart,
  Disconnected,
  Done,
  InstallState,
  ItemView,
  FetchLine,
  IcmInfo,
  LoginLine,
  LoginNeeds,
  Poll,
  Status,
  ToolStatus,
} from './lib/types';

const hint = { code: 'c', message: 'm' };
const installs: InstallState[] = [
  { state: 'missing' },
  { state: 'installed', version: '1', path: '/x' },
  { state: 'elsewhere', version: '1', path: '/x' },
  { state: 'update_available', version: '1', path: '/x' },
  { state: 'newer_than_pinned', version: '1', path: '/x' },
  { state: 'managed_by_icm' },
  { state: 'unreadable', reason: 'r' },
];
const auths: AuthState[] = [
  { state: 'signed_in' },
  { state: 'signed_out' },
  { state: 'not_needed' },
  { state: 'unknown', reason: 'r' },
];
const logins: LoginNeeds[] = [{ kind: 'browser' }, { kind: 'key', field: 'f' }, { kind: 'nothing' }];
const tool: ToolStatus = {
  id: 'a',
  title: 'a',
  description: '',
  install: { state: 'missing' },
  target: '1',
  auth: { state: 'signed_in' },
  login: { kind: 'browser' },
  update_waits: false,
  hints: [hint],
};
const done: Done = { message: 'm', hints: [hint], status: tool };
const status: Status = {
  icm: { name: 'n', version: '1', path: '/p', manifest: '/p/icm.toml' },
  cloud: 'https://x',
  tools: [tool],
  hints: [hint],
};
// An ICM without a manifest.
const icmInfo: IcmInfo = { name: 'n', version: null, path: '/p', manifest: null };
const itemViews: ItemView[] = [
  { id: 'a', done, error: null },
  { id: 'b', done: null, error: 'e' },
];
const authDone: AuthDone = { output: '', status: tool };
const deviceStart: DeviceStart = { origin: 'o', user_code: 'c', verify_url: 'u', expires_in: 1, interval: 1 };
const polls: Poll[] = [
  { state: 'waiting', interval: 1 },
  { state: 'connected', origin: 'o', credential: 'runner' },
  { state: 'expired' },
];
const clouds: CloudStatus[] = [
  { state: 'not_connected' },
  {
    state: 'connected',
    origin: 'o',
    credential: 'app',
    person: { name: 'n', email: 'e' },
    device: { id: 'i', name: 'n', kind: 'desktop' },
  },
  { state: 'revoked', origin: 'o', reason: 'r' },
  { state: 'expired', origin: 'o', reason: 'r' },
  { state: 'unreachable', origin: 'o', reason: 'r' },
];
const browserStart: BrowserStart = { origin: 'o', port: 1, manual_url: 'u' };
const disconnected: Disconnected = { signed_out: false, note: 'n' };
const cloudIcms: CloudIcms = { icms: [{ id: '1', name: 'n', remote_url: 'u' }], hints: [hint] };
const commandError: CommandError = { code: 'failed', message: 'm' };
const loginLine: LoginLine = { id: 'a', line: 'l' };
const fetchLine: FetchLine = { id: 'a', line: 'l' };

/** The tag of a union member, if it has one. */
const tag = (v: Record<string, unknown>) => (v.state ?? v.kind) as string | undefined;

/** Every key of `actual` is expected and every expected key is there, all the
 * way down. Unions are matched by their tag. `null` on either side is a value. */
function sameShape(actual: unknown, expected: unknown, where: string): void {
  if (actual === null || expected === null || typeof actual !== 'object') return;
  if (Array.isArray(actual)) {
    expect(Array.isArray(expected), where).toBe(true);
    const first = (expected as unknown[])[0];
    actual.forEach((item, i) => sameShape(item, first, `${where}[${i}]`));
    return;
  }
  const a = actual as Record<string, unknown>;
  const e = expected as Record<string, unknown>;
  expect(Object.keys(a).sort(), where).toEqual(Object.keys(e).sort());
  for (const key of Object.keys(a)) {
    const pick = unionOf(key);
    const value = a[key];
    if (pick && value && typeof value === 'object') {
      const match = pick.find((m) => tag(m as Record<string, unknown>) === tag(value as Record<string, unknown>));
      expect(match, `${where}.${key}: tag ${tag(value as Record<string, unknown>)}`).toBeDefined();
      sameShape(value, match, `${where}.${key}`);
    } else {
      sameShape(value, e[key], `${where}.${key}`);
    }
  }
}

function unionOf(key: string): object[] | null {
  if (key === 'install') return installs;
  if (key === 'auth') return auths;
  if (key === 'login') return logins;
  return null;
}

function eachMatches(actual: Record<string, unknown>[], union: object[], where: string) {
  for (const v of actual) {
    const match = union.find((m) => tag(m as Record<string, unknown>) === tag(v));
    expect(match, `${where}: tag ${tag(v)}`).toBeDefined();
    sameShape(v, match, where);
  }
  // Each tag the page knows comes from the core too.
  expect(actual.map(tag).sort()).toEqual(union.map((m) => tag(m as Record<string, unknown>)).sort());
}

describe('the JSON of the core fits types.ts', () => {
  it('status with every install, sign-in and login state', () => {
    sameShape(core.status, status, 'status');
    expect(core.status.tools.map((t) => t.install.state).sort()).toEqual(installs.map((i) => i.state).sort());
    const seenAuth = new Set(core.status.tools.map((t) => t.auth.state));
    expect([...seenAuth].sort()).toEqual(auths.map((a) => a.state).sort());
    const seenLogin = new Set(core.status.tools.map((t) => t.login.kind));
    expect([...seenLogin].sort()).toEqual(logins.map((l) => l.kind).sort());
  });

  it('the answers of the commands', () => {
    sameShape(core.icm_info, icmInfo, 'icm_info');
    expect(core.icm_info.manifest).toBeNull();
    sameShape(core.done, done, 'done');
    sameShape(core.item_view, itemViews, 'item_view');
    sameShape(core.auth_done, authDone, 'auth_done');
    sameShape(core.device_start, deviceStart, 'device_start');
    sameShape(core.browser_start, browserStart, 'browser_start');
    sameShape(core.disconnected, disconnected, 'disconnected');
    sameShape(core.cloud_icms, cloudIcms, 'cloud_icms');
    sameShape(core.command_error, commandError, 'command_error');
    sameShape(core.login_line, loginLine, 'login_line');
    sameShape(core.fetch_line, fetchLine, 'fetch_line');
    eachMatches(core.poll, polls, 'poll');
    eachMatches(core.cloud_status, clouds, 'cloud_status');
  });
});
