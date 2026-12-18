// Builds the window with the fake backend for `npm run screens`.
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  build: {
    outDir: 'dist-screens',
    emptyOutDir: true,
    rollupOptions: { input: 'screens.html' },
  },
});
