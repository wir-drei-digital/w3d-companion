// The window with the fake backend, for the pictures in docs/screens
// (`npm run screens`). Never part of the app.
import { mount } from 'svelte';
import App from './App.svelte';
import { FakeBackend, FETCH_FAILURES, scenario, SIGN_IN_FAILURES } from './lib/fake';
import './app.css';

const name = new URLSearchParams(location.search).get('scenario') ?? 'main';
const backend = new FakeBackend(scenario(name));
(window as unknown as { backend: FakeBackend }).backend = backend;
(window as unknown as { fetchFailures: Record<string, string> }).fetchFailures = FETCH_FAILURES;
(window as unknown as { signInFailures: Record<string, string> }).signInFailures = SIGN_IN_FAILURES;
mount(App, {
  target: document.getElementById('app')!,
  // Polls come quickly, so the pictures need no long waiting.
  props: { backend, sleep: (ms: number) => new Promise<void>((r) => setTimeout(r, Math.min(ms, 200))) },
});
