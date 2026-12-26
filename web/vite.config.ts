import { readFileSync } from 'node:fs';
import { fileURLToPath, URL } from 'node:url';
import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

const developmentServer = process.env.CLARITY_DEV_SERVER_ORIGIN ?? 'http://127.0.0.1:3000';
const developmentWebPort = Number(process.env.CLARITY_DEV_WEB_PORT ?? '5173');

export default defineConfig({
  // The lab disables reloads. Keep its prebundled dependencies independent
  // of dev servers and test runners that can refresh the default cache.
  ...(process.env.CLARITY_TEST_VOICE === '1' && { cacheDir: 'node_modules/.vite/voice-lab' }),
  plugins: [react(), {
    name: 'voice-lab-meter',
    apply: (_, env) => env.command === 'build' && env.mode === 'test',
    generateBundle() {
      this.emitFile({
        type: 'asset', fileName: 'assets/voice-gaps.js',
        source: readFileSync(new URL('./scripts/voice-gaps.mjs', import.meta.url)),
      });
    },
  }],
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  server: {
    host: '127.0.0.1',
    // A hot reload during a real call tears down every peer and invalidates
    // the measurements. Keep the isolated media lab on one build per run.
    ...(process.env.CLARITY_TEST_VOICE === '1' && { watch: null, hmr: false }),
    // What both clients show is read from the desktop app's own files.
    fs: { allow: ['.', ...['fonts', 'icons', 'coast.svg'].map((path) =>
      fileURLToPath(new URL(`../crates/clarity-desktop/assets/${path}`, import.meta.url)))] },
    port: developmentWebPort,
    proxy: {
      '/api': { target: developmentServer, ws: true },
      '/healthz': { target: developmentServer },
      '/readyz': { target: developmentServer },
    },
  },
  build: {
    sourcemap: false,
    target: 'es2022',
  },
  test: {
    globals: true,
    environment: 'jsdom',
    setupFiles: ['./src/testing/setup-tests.ts'],
    include: ['src/**/*.test.{ts,tsx}'],
    coverage: { reporter: ['text', 'html'] },
  },
});
