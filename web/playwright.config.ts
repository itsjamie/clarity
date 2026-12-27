import { defineConfig, devices } from '@playwright/test';
import { generateKeyPairSync, randomUUID } from 'node:crypto';

const testServerPort = process.env.CLARITY_TEST_SERVER_PORT ?? '3000';
const testServerOrigin = `http://127.0.0.1:${testServerPort}`;
const testWebPort = process.env.CLARITY_TEST_WEB_PORT ?? '5173';
const testWebOrigin = `http://127.0.0.1:${testWebPort}`;
const groupTest = process.env.CLARITY_TEST_GROUPS === '1';
const restartGroups = groupTest && process.env.CLARITY_GROUPS_RESTART === '1';
const voiceTest = groupTest && process.env.CLARITY_TEST_VOICE === '1';
const soak = voiceTest && /^[a-f0-9]{12}$/.test(process.env.CLARITY_SOAK_ID ?? '');
const remote = (soak && process.env.CLARITY_SOAK_REMOTE === '1') ||
  (voiceTest && !!process.env.CLARITY_VOICE_REMOTE_IP);
const allowedOrigins = [testWebOrigin, testServerOrigin];
if (voiceTest && process.env.CLARITY_VOICE_NATIVE === '1') {
  // The native identity challenge includes the loopback forwarder's port.
  allowedOrigins.push(`http://127.0.0.1:${Number(testServerPort) + 1}`);
}
const isolated = groupTest || process.env.CLARITY_FORCE_RELAY === '1' || process.env.CLARITY_TEST_ROTATION === '1';
// Generate a disposable signing identity once for this isolated run. Workers
// inherit it so the browser can import it into its test-only IndexedDB.
if (groupTest && !process.env.CLARITY_TEST_GROUP_KEY) {
  process.env.CLARITY_TEST_GROUP_KEY = JSON.stringify(generateKeyPairSync('ed25519').privateKey.export({ format: 'jwk' }));
}
// Where the server of the group tests looks for GIFs. A test that needs some
// starts a stand-in there.
if (groupTest) process.env.CLARITY_TEST_GIFS ??= `http://127.0.0.1:${Number(testServerPort) + 2}`;
const crossBrowser = process.env.CLARITY_CROSS_BROWSER === '1';

export default defineConfig({
  testDir: './tests',
  ...(soak ? { outputDir: '../target/voice-lab/mixed-' + process.env.CLARITY_SOAK_ID + '/results' } : {}),
  fullyParallel: false,
  forbidOnly: Boolean(process.env.CI),
  retries: !soak && process.env.CI ? 2 : 0,
  workers: 1,
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: soak || remote || restartGroups ? testServerOrigin : testWebOrigin,
    trace: isolated ? 'off' : 'on-first-retry',
    video: soak ? 'off' : 'retain-on-failure',
    permissions: [],
    launchOptions: voiceTest ? { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream',
      ...(process.env.CLARITY_TEST_WAVE ? ['--use-file-for-fake-audio-capture=' + process.env.CLARITY_TEST_WAVE] : []),
      '--autoplay-policy=no-user-gesture-required', '--mute-audio'] } : {},
  },
  projects: crossBrowser ? [
    { name: 'firefox', testMatch: '**/admission.spec.ts', use: devices['Desktop Firefox'] },
    { name: 'webkit', testMatch: '**/admission.spec.ts', use: devices['Desktop Safari'] },
  ] : process.env.CLARITY_TEST_EDGE === '1'
    ? [{ name: 'edge', use: { ...devices['Desktop Edge'], channel: 'msedge', video: 'off', launchOptions: { args: ['--mute-audio'] } } }]
    : [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
  webServer: [
    {
      command: process.env.CLARITY_TEST_SERVER_BINARY ?? 'cargo run --locked -p clarity-server',
      cwd: '..',
      url: `${testServerOrigin}/readyz`,
      reuseExistingServer: !isolated && !process.env.CI,
      timeout: 120_000,
      env: {
        ...process.env,
        APP_ENV: 'development',
        APP_BIND_ADDRESS: `127.0.0.1:${testServerPort}`,
        PUBLIC_BASE_URL: testServerOrigin,
        ALLOWED_ORIGINS: allowedOrigins.join(','),
        // The native and sharing suites can create 13 rooms on loopback in under a minute.
        ROOM_CREATION_RATE_LIMIT: process.env.ROOM_CREATION_RATE_LIMIT ?? '30',
        AUTH_RATE_LIMIT: '100',
        ...(voiceTest && process.env.CLARITY_EVICTION_OUTAGE === '1'
          ? { METRICS_BIND_ADDRESS: '127.0.0.1:3189' } : {}),
        VOICE_ADDRESS: soak ? '127.0.0.1:17980' : !voiceTest ? '' :
          process.env.CLARITY_EVICTION_OUTAGE === '1' ? '127.0.0.1:17881' : '127.0.0.1:17880',
        VOICE_API_KEY: 'localtest',
        VOICE_API_SECRET: voiceTest ? process.env.CLARITY_LAB_SECRET! : '',
        GROUPS_DB_PATH: soak ? 'target/voice-lab/mixed-' + process.env.CLARITY_SOAK_ID + '/groups.db' : `target/groups-test-${randomUUID()}.sqlite3`,
        // Tests never contact the GIF service itself.
        GROUPS_GIFS: process.env.CLARITY_TEST_GIFS ?? 'off',
        GROUPS_CREATOR_KEY: groupTest ? Buffer.from((JSON.parse(process.env.CLARITY_TEST_GROUP_KEY!) as { x: string }).x, 'base64url').toString('base64') : '',
      },
    },
    {
      command: 'node node_modules/vite/bin/vite.js --mode test --strictPort',
      url: testWebOrigin,
      reuseExistingServer: !isolated && !process.env.CI,
      timeout: 120_000,
      env: {
        ...process.env,
        VITE_ENABLE_SYNTHETIC_CAPTURE: 'true',
        CLARITY_DEV_SERVER_ORIGIN: testServerOrigin,
        CLARITY_DEV_WEB_PORT: testWebPort,
      },
    },
  ].slice(0, remote || restartGroups ? 0 : soak ? 1 : 2),
});
