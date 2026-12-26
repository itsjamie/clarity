import { expect, test } from '@playwright/test';

import { monitorRelay } from './relay-probe';
import {
  enableSyntheticCapture, expectWatching, openRoom, openTab, shareScreen, statValue, viewerInvite,
} from './rooms';

const relay = process.env.CLARITY_FORCE_RELAY === '1';
const rotate = process.env.CLARITY_TEST_ROTATION === '1';
const path = relay ? 'relay' : 'direct';
const shownPath = relay ? 'Through the server' : 'Direct';
test.describe('ICE connectivity', () => {
  test.skip(!relay && !rotate, 'Run with the documented coturn or direct credential rotation setup.');

  test(`selects a ${path} path and carries video with temporary credentials`, async ({ browser, page, baseURL }) => {
    test.setTimeout(100_000);
    await page.addInitScript(monitorRelay, relay);
    await enableSyntheticCapture(page);
    await openRoom(page);
    await shareScreen(page);

    const viewerContext = await browser.newContext();
    await viewerContext.addInitScript(monitorRelay, relay);
    const viewer = await viewerContext.newPage();
    await viewer.goto(await viewerInvite(page, baseURL));
    await expectWatching(viewer, 25_000);
    const viewerPath = statValue(await openTab(viewer, 'Stats'), 'Connection');
    await expect(viewerPath).toHaveText(shownPath, { timeout: 15_000 });
    const stats = await openTab(page, 'Stats');
    const presenterPath = statValue(stats, 'Connection');
    await expect(presenterPath).toHaveText(shownPath, { timeout: 15_000 });

    if (rotate) {
      await Promise.all([page, viewer].map((peer) =>
        expect.poll(() => peer.evaluate(() => window.relayProbe().renewed), { timeout: 30_000 }).toBe(true)));
      await stats.getByRole('button', { name: 'Restart connection' }).click();
      await Promise.all([page, viewer].map((peer) =>
        expect.poll(() => peer.evaluate(() => window.relayProbe().restarted), { timeout: 20_000 }).toBe(true)));
      const frames = () => viewer.locator('video').evaluate((video) =>
        (video as HTMLVideoElement).getVideoPlaybackQuality().totalVideoFrames);
      await expect.poll(frames, { timeout: 10_000 }).toBeGreaterThan(await frames());
      await expect(presenterPath).toHaveText(shownPath);
      await expect(viewerPath).toHaveText(shownPath);
    }

    await viewerContext.close();
  });
});
