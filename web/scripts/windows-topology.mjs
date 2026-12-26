// Physical display regression. The operator performs the hardware action on the presenter.
import { chromium } from '@playwright/test';
import { createInterface } from 'node:readline/promises';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';

const scenario = process.argv[2];
const actions = {
  'close-window': 'Close only the shared test window',
  'unplug-display': 'Unplug the display being shared',
  'mixed-dpi-dock': 'Dock the laptop and move the shared window to the differently scaled display',
};
if (!Object.hasOwn(actions, scenario) || !process.env.CLARITY_TEST_INVITE) {
  throw new Error('Set CLARITY_TEST_INVITE and choose close-window, unplug-display, or mixed-dpi-dock.');
}
const output = process.env.CLARITY_TEST_OUTPUT ?? 'test-results/windows-topology';
await mkdir(output, { recursive: true });
const input = createInterface({ input: process.stdin, output: process.stdout });
const browser = await chromium.launch({ channel: 'msedge' });
try {
  const page = await browser.newPage({ viewport: { width: 2560, height: 1440 } });
  await page.addInitScript(() => {
    window.testPeers = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(...args) { super(...args); window.testPeers.push(this); }
    };
  });
  await page.goto(process.env.CLARITY_TEST_INVITE);
  const video = page.locator('video').first();
  await page.waitForFunction(() => document.querySelector('video')?.getVideoPlaybackQuality().totalVideoFrames > 5);
  await page.evaluate(() => { window.originalPeer = window.testPeers.find(peer => peer.connectionState === 'connected'); });
  await video.screenshot({ path: join(output, scenario + '-before.png') });
  await input.question(actions[scenario] + ', check the presenter status, then press Enter. ');
  if (scenario === 'mixed-dpi-dock') {
    const initial = await video.evaluate(v => v.getVideoPlaybackQuality().totalVideoFrames);
    await page.waitForFunction(n => document.querySelector('video')?.getVideoPlaybackQuality().totalVideoFrames > n + 15, initial);
    await video.screenshot({ path: join(output, scenario + '-after.png') });
    console.log('Video continued. Compare the two captures for the same window, readable text and an uncropped frame.');
  } else {
    const status = page.getByRole('heading', { name: 'Waiting for the presenter to share' });
    await status.waitFor({ timeout: 45000 });
    console.log('Viewer status: ' + await status.innerText());
    await page.screenshot({ path: join(output, scenario + '-idle.png') });
    await input.question('Choose another source in the same presenter room, then press Enter. ');
    await status.waitFor({ state: 'hidden' });
    await video.evaluate(async video => {
      await new Promise((resolve, reject) => {
        const timeout = setTimeout(() => reject(new Error('Replacement video stalled')), 15000);
        video.requestVideoFrameCallback(() => { clearTimeout(timeout); resolve(); });
      });
    });
    if (!await page.evaluate(() => window.testPeers.length === 1 && window.originalPeer?.connectionState === 'connected')) {
      throw new Error('The original viewer connection did not survive capture loss.');
    }
    await video.screenshot({ path: join(output, scenario + '-after.png') });
  }
} finally { input.close(); await browser.close(); }
