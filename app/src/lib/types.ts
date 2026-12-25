// The JSON the core gives (`w3d status --json` and the commands of the app).

export interface Hint {
  code: string;
  message: string;
}

export type InstallState =
  | { state: 'missing' }
  | { state: 'installed'; version: string; path: string }
  | { state: 'elsewhere'; version: string; path: string }
  | { state: 'update_available'; version: string; path: string }
  | { state: 'newer_than_pinned'; version: string; path: string }
  | { state: 'managed_by_icm' }
  | { state: 'unreadable'; reason: string };

export type AuthState =
  | { state: 'signed_in' }
  | { state: 'signed_out' }
  | { state: 'not_needed' }
  | { state: 'unknown'; reason: string };

export type LoginNeeds =
  | { kind: 'browser' }
  | { kind: 'key'; field: string }
  | { kind: 'nothing' };

export interface ToolStatus {
  id: string;
  title: string;
  description: string;
  install: InstallState;
  target: string | null;
  auth: AuthState;
  login: LoginNeeds;
  /** Whether `update_all` takes this tool; the rule lives in the core. */
  update_waits: boolean;
  hints: Hint[];
}

export interface IcmInfo {
  name: string;
  version: string | null;
  path: string;
  /** `null` when the ICM has no `icm.toml`: it then names no tools. */
  manifest: string | null;
}

export interface Status {
  icm: IcmInfo;
  cloud: string | null;
  tools: ToolStatus[];
  hints: Hint[];
}

export interface Done {
  message: string;
  hints: Hint[];
  status: ToolStatus;
}

export interface ItemView {
  id: string;
  done: Done | null;
  error: string | null;
}

export interface AuthDone {
  output: string;
  status: ToolStatus;
}

export interface DeviceStart {
  origin: string;
  user_code: string;
  verify_url: string;
  expires_in: number;
  interval: number;
}

/** How this machine is connected: `app` in the browser (the cloud names the
 * person and the ICMs), `runner` by device code (it names neither). */
export type Credential = 'app' | 'runner';

export type Poll =
  | { state: 'waiting'; interval: number }
  | { state: 'connected'; origin: string; credential: Credential | null }
  | { state: 'expired' };

/** Who this machine acts for, as `GET /api/me` says. */
export interface Person {
  name: string;
  email: string;
}

/** This machine as the cloud knows it. */
export interface CloudDevice {
  id: string;
  name: string;
  kind: string;
}

export type CloudStatus =
  | { state: 'not_connected' }
  | {
      state: 'connected';
      origin: string;
      credential: Credential | null;
      person: Person | null;
      device: CloudDevice | null;
    }
  /** Ended in the cloud; this machine forgot token and address. */
  | { state: 'revoked'; origin: string; reason: string }
  | { state: 'expired'; origin: string; reason: string }
  | { state: 'unreachable'; origin: string; reason: string };

/** A sign-in in the browser as it starts. `manual_url` is set when the browser
 * did not open: the page shows it to copy. */
export interface BrowserStart {
  origin: string;
  port: number;
  manual_url: string | null;
}

/** What `cloud_disconnect` did at the cloud. */
export interface Disconnected {
  signed_out: boolean;
  note: string | null;
}

export interface CloudIcm {
  id: string;
  name: string;
  /** The HTTPS remote of the ICM's own git; the core clones only from there. */
  remote_url: string | null;
}

export interface CloudIcms {
  icms: CloudIcm[];
  hints: Hint[];
}

/** One line of a running sign-in in the browser (event `login_line`). */
export interface LoginLine {
  id: string;
  line: string;
}

/** One line git prints while it fetches an ICM (event `fetch_line`). */
export interface FetchLine {
  id: string;
  line: string;
}

export interface CommandError {
  code: string;
  message: string;
}
