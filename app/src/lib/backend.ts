// The page talks to the core only through these calls. Each is one Tauri
// command, and each command is one method of `w3d_core::App`
// (`src-tauri/src/commands.rs`; a Rust test keeps both lists the same).
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  AuthDone,
  BrowserStart,
  CloudIcms,
  CloudStatus,
  CommandError,
  DeviceStart,
  Disconnected,
  Done,
  FetchLine,
  IcmInfo,
  ItemView,
  LoginLine,
  Poll,
  Status,
} from './types';

export interface Backend {
  status(): Promise<Status>;
  /** Opens the folder dialog; `null` when the person closes it. */
  chooseFolder(): Promise<IcmInfo | null>;
  install(id: string): Promise<Done>;
  update(id: string): Promise<Done>;
  updateAll(): Promise<ItemView[]>;
  /** `key` comes straight from the password field and is not kept. */
  login(id: string, key: string | null): Promise<AuthDone>;
  cancelLogin(): Promise<void>;
  logout(id: string): Promise<AuthDone>;
  /** Opens the cloud in the browser and listens on this machine for its answer. */
  cloudBrowserStart(address: string): Promise<BrowserStart>;
  /** Waits for the confirmation in the browser; then the cloud names the person. */
  cloudBrowserWait(): Promise<CloudStatus>;
  /** Stops the sign-in in the browser; the wait then fails with «abgebrochen». */
  cancelCloudBrowser(): Promise<void>;
  /** The device code, for a machine without a browser. */
  cloudConnect(address: string): Promise<DeviceStart>;
  cloudPoll(): Promise<Poll>;
  /** Asks the cloud; each call renews the token, so only on open and «Neu prüfen». */
  cloudStatus(): Promise<CloudStatus>;
  cloudDisconnect(): Promise<Disconnected>;
  cloudIcms(): Promise<CloudIcms>;
  /** Asks for a place in a folder dialog, fetches the ICM `id` there with git
   * and makes it the ICM of the app; `null` when the person closes the dialog. */
  cloudFetch(id: string): Promise<IcmInfo | null>;
  /** Stops the fetch that runs; it then fails with «abgebrochen». */
  cancelFetch(): Promise<void>;
  /** Opens the address where the code of the cloud is confirmed; the core picks it. */
  openVerifyUrl(): Promise<void>;
  /** What the first start of the app did, once. */
  setupNote(): Promise<string | null>;
  /** Each line a running sign-in in the browser prints (the event `login_line`).
   * Gives back the function that stops listening. */
  onLoginLine(handler: (line: LoginLine) => void): Promise<() => void>;
  /** Each line git prints while it fetches (the event `fetch_line`). */
  onFetchLine(handler: (line: FetchLine) => void): Promise<() => void>;
}

function call(name: string, args?: Record<string, unknown>): Promise<any> {
  return invoke(name, args);
}

export const tauriBackend: Backend = {
  status: () => call('status'),
  chooseFolder: () => call('choose_folder'),
  install: (id) => call('install', { id }),
  update: (id) => call('update', { id }),
  updateAll: () => call('update_all'),
  login: (id, key) => call('login', { id, key }),
  cancelLogin: () => call('cancel_login'),
  logout: (id) => call('logout', { id }),
  cloudBrowserStart: (address) => call('cloud_browser_start', { address }),
  cloudBrowserWait: () => call('cloud_browser_wait'),
  cancelCloudBrowser: () => call('cancel_cloud_browser'),
  cloudConnect: (address) => call('cloud_connect', { address }),
  cloudPoll: () => call('cloud_poll'),
  cloudStatus: () => call('cloud_status'),
  cloudDisconnect: () => call('cloud_disconnect'),
  cloudIcms: () => call('cloud_icms'),
  cloudFetch: (id) => call('cloud_fetch', { id }),
  cancelFetch: () => call('cancel_fetch'),
  openVerifyUrl: () => call('open_verify_url'),
  setupNote: () => call('setup_note'),
  onLoginLine: (handler) => listen<LoginLine>('login_line', (event) => handler(event.payload)),
  onFetchLine: (handler) => listen<FetchLine>('fetch_line', (event) => handler(event.payload)),
};

/** The sentence of an error from the core, or of anything else that failed. */
export function errorText(error: unknown): string {
  const e = error as Partial<CommandError> | undefined;
  if (e && typeof e.message === 'string') return e.message;
  return String(error);
}

export function errorCode(error: unknown): string | null {
  const e = error as Partial<CommandError> | undefined;
  return e && typeof e.code === 'string' ? e.code : null;
}
