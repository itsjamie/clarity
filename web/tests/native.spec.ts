import { spawn } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { expect, test } from '@playwright/test';

import { monitorRelay } from './relay-probe';
import {
  closeRoom, enableSyntheticCapture, openRoom, openTab, roomState, shareScreen, statValue, viewerInvite,
} from './rooms';

const server = 'http://127.0.0.1:' + (process.env.CLARITY_TEST_SERVER_PORT ?? '3000');

function native(binary: string, args: string[], extra: NodeJS.ProcessEnv = {}) {
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const child = spawn(resolve('../target/debug', binary + suffix), args, {
    windowsHide: true,
    env: { ...process.env, CLARITY_MEDIA_HEADLESS: '1', ...extra },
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
      const video = page.getByRole('group', { name: 'Shared screen' }).locator('video');
      await expect(video).toBeVisible({ timeout: 15_000 });
      await expect.poll(() => video.evaluate((element: HTMLVideoElement) =>
        element.videoWidth === 640 && element.videoHeight === 360 &&
        element.getVideoPlaybackQuality().totalVideoFrames > 5,
      ), { timeout: 15_000 }).toBe(true);
      await expect(statValue(await openTab(page, 'Stats'), 'Sound packets lost')).toHaveText(/^\d+$/u, { timeout: 10_000 });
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
      await page.getByRole('button', { name: 'Export report' }).click();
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
    await enableSyntheticCapture(page);
    await page.addInitScript(() => sessionStorage.setItem('clarity:test:synthetic-tone', 'enabled'));
    await openRoom(page);
    const stats = await openTab(page, 'Stats');
    await stats.getByLabel('Preferred codec').selectOption('VP8');
    await shareScreen(page);
    const invite = await viewerInvite(page, server);
    const viewer = native('examples/browser_viewer', []);
    try {
      viewer.input.end(invite + '\n');
      const samples = () => viewer.read().match(/decoded motion and audio/gu)?.length ?? 0;
      await expect.poll(samples, { timeout: 32_000 }).toBeGreaterThan(0);
      if (rotate) {
        const path = statValue(stats, 'Connection');
        await expect(path).toHaveText('Through the server');
        await expect.poll(() => page.evaluate(() => window.relayProbe().renewed), { timeout: 30_000 }).toBe(true);
        await stats.getByRole('button', { name: 'Restart connection' }).click();
        await expect.poll(() => page.evaluate(() => window.relayProbe().restarted), { timeout: 20_000 }).toBe(true);
        await expect.poll(samples, { timeout: 10_000 }).toBeGreaterThan(samples() + 2);
        await expect(path).toHaveText('Through the server');
      }
    } finally {
      await viewer.stop();
    }
  });

  // The page closes its connections when it goes. That once ended the session of
  // everyone who watched with the desktop app.
  test('native viewer waits while the presenter loads the page again', async ({ page }) => {
    test.setTimeout(80_000);
    await enableSyntheticCapture(page);
    await page.addInitScript(() => sessionStorage.setItem('clarity:test:synthetic-tone', 'enabled'));
    const share = async () => {
      await (await openTab(page, 'Stats')).getByLabel('Preferred codec').selectOption('VP8');
      await shareScreen(page);
    };
    await openRoom(page);
    await share();
    const viewer = native('examples/browser_viewer', [], { CLARITY_TEST_NATIVE_STAYS: '1' });
    try {
      viewer.input.end(await viewerInvite(page, server) + '\n');
      const samples = () => viewer.read().match(/decoded motion and audio/gu)?.length ?? 0;
      await expect.poll(samples, { timeout: 32_000 }).toBeGreaterThan(0);

      await page.reload();
      await expect(roomState(page)).toHaveText('Not sharing');
      const before = samples();
      await share();
      await expect.poll(samples, { timeout: 20_000 }).toBeGreaterThan(before + 1);

      await closeRoom(page);
      await expect.poll(() => viewer.read()).toContain('the session ended: Ok(RoomClosed)');
    } finally {
      await viewer.stop();
    }
  });
});
