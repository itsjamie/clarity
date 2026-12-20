import { spawn } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { expect, test } from '@playwright/test';

import { monitorRelay } from './relay-probe';

const server = 'http://127.0.0.1:' + (process.env.CLARITY_TEST_SERVER_PORT ?? '3000');

function native(binary: string, args: string[]) {
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const child = spawn(resolve('../target/debug', binary + suffix), args, {
    windowsHide: true,
    env: { ...process.env, CLARITY_MEDIA_HEADLESS: '1' },
  });
  let output = '';
  let failure: Error | undefined;
  child.on('error', (error) => { failure = error; });
  child.stdout.setEncoding('utf8').on('data', (chunk: string) => { output += chunk; });
  let diagnostic = '';
  child.stderr.setEncoding('utf8').on('data', (chunk: string) => {
    diagnostic = (diagnostic + chunk).slice(-2048);
  });
  return {
    input: child.stdin,
    read() {
      if (failure) throw failure;
      if (child.exitCode) throw new Error(binary + ' failed with code ' + child.exitCode + ' ' + diagnostic.replace(/#\S+/gu, '#[redacted]'));
      return output;
    },
    async stop() {
      if (!child.pid || child.exitCode !== null || child.signalCode !== null) return;
      const closed = once(child, 'close');
      child.kill();
      await closed;
    },
  };
}

test.describe('Native interoperability', () => {
  test.skip(process.env.CLARITY_NATIVE_TESTS !== '1', 'Requires the Rust client and GStreamer.');
  test.setTimeout(45_000);

  test('browser decodes progressing native VP8 video', async ({ page, baseURL }) => {
    const host = native('clarity', [
      'present', '--server', server, '--synthetic', '--codec', 'vp8',
      '--width', '640', '--height', '360',
    ]);
    try {
      const invitation = () => host.read().split(/\s+/u).find((word) => word.startsWith(server + '/r/'));
      await expect.poll(() => Boolean(invitation()), { timeout: 15_000 }).toBe(true);
      const url = new URL(invitation()!);
      url.host = new URL(baseURL!).host;
      await page.addInitScript(() => {
        localStorage.setItem('clarity:settings', JSON.stringify({ viewerMuted: true }));
      });
      await page.goto(url.href);
      const video = page.locator('.shared-video');
      await expect(video).toBeVisible({ timeout: 15_000 });
      await expect.poll(() => video.evaluate((element: HTMLVideoElement) =>
        element.videoWidth === 640 && element.videoHeight === 360 &&
        element.getVideoPlaybackQuality().totalVideoFrames > 5,
      ), { timeout: 15_000 }).toBe(true);
      await page.getByRole('tab', { name: 'Diagnostics' }).click();
      await expect(page.getByText(/Audio ·/u)).toBeVisible({ timeout: 10_000 });
      // A muted HTML element can leave the browser energy counter at
      // zero. Measure the decoded track directly through a silent graph.
      const rms = await video.evaluate(async (element: HTMLVideoElement) => {
        const stream = element.srcObject as MediaStream;
        const audio = new AudioContext();
        try {
          const analyser = audio.createAnalyser();
          const silent = audio.createGain();
          silent.gain.value = 0;
          audio.createMediaStreamSource(stream).connect(analyser).connect(silent).connect(audio.destination);
          await audio.resume();
          const samples = new Float32Array(analyser.fftSize);
          for (let n = 0; n < 40; n++) {
            await new Promise((resolve) => window.setTimeout(resolve, 100));
            analyser.getFloatTimeDomainData(samples);
            const energy = Math.sqrt(samples.reduce((sum, x) => sum + x * x, 0) / samples.length);
            if (energy > 0.01) return energy;
          }
          return 0;
        } finally {
          await audio.close();
        }
      });
      expect(rms).toBeGreaterThan(0.01);
      const download = page.waitForEvent('download');
      await page.getByRole('button', { name: 'Export redacted report' }).click();
      const report = JSON.parse(await readFile(await (await download).path(), 'utf8')) as {
        context: { media: { audio: { packetsLost?: number } } };
      };
      expect(report.context.media.audio.packetsLost).toEqual(expect.any(Number));
    } finally {
      await host.stop();
    }
  });

  test('native receiver decodes changing browser frames', async ({ page }) => {
    const rotate = process.env.CLARITY_TEST_NATIVE_ROTATION === '1';
    if (rotate) {
      test.setTimeout(90_000);
      await page.addInitScript(monitorRelay, true);
    }
    await page.addInitScript(() => {
      sessionStorage.setItem('clarity:test:synthetic-capture', 'enabled');
      sessionStorage.setItem('clarity:test:synthetic-tone', 'enabled');
    });
    await page.goto('/welcome');
    await page.getByRole('button', { name: 'Open room' }).click();
    await page.getByLabel('Codec').selectOption('VP8');
    await page.getByRole('button', { name: 'Share my screen' }).click();
    await expect(page.getByRole('button', { name: 'Stop sharing' })).toBeVisible();
    const invite = await page.evaluate(() =>
      sessionStorage.getItem('clarity:room:' + location.pathname.split('/').at(-1) + ':viewer-url'));
    if (!invite || new URL(invite).origin !== server) throw new Error('Expected a local invitation');
    const viewer = native('examples/browser_viewer', []);
    try {
      viewer.input.end(invite + '\n');
      const samples = () => viewer.read().match(/decoded motion and audio/gu)?.length ?? 0;
      await expect.poll(samples, { timeout: 32_000 }).toBeGreaterThan(0);
      if (rotate) {
        await page.getByRole('tab', { name: 'Room', exact: true }).click();
        const card = page.locator('.peer-card').first();
        await card.getByText('Connection details', { exact: true }).click();
        const path = card.getByText('TURN relay', { exact: true });
        await expect(path).toBeVisible();
        await expect.poll(() => page.evaluate(() => window.relayProbe().renewed), { timeout: 30_000 }).toBe(true);
        await card.getByRole('button', { name: 'Restart ICE' }).click();
        await expect.poll(() => page.evaluate(() => window.relayProbe().restarted), { timeout: 20_000 }).toBe(true);
        await expect.poll(samples, { timeout: 10_000 }).toBeGreaterThan(samples() + 2);
        await expect(path).toBeVisible();
      }
    } finally {
      await viewer.stop();
    }
  });
});
