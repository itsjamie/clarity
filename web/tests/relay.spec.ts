import { expect, test } from '@playwright/test';

declare global {
  interface Window {
    relayProbe: () => { renewed: boolean; restarted: boolean };
  }
}

// Inspect the actual configuration and negotiated ICE generation without
// exposing credentials, SDP or candidate addresses to the test runner.
function monitorRelay(relay: boolean): void {
  if (relay) sessionStorage.setItem('clarity:test:force-relay', 'enabled');
  const NativePeer = window.RTCPeerConnection;
  window.RTCPeerConnection = class extends NativePeer {
    constructor(configuration?: RTCConfiguration) {
      super(configuration);
      const expiry = () => Number(this.getConfiguration().iceServers?.[0]?.username?.split(':')[0]);
      const firstExpiry = expiry();
      const generation = () => this.currentLocalDescription?.sdp.match(/^a=ice-ufrag:(.+)$/mu)?.[1];
      let firstGeneration: string | undefined;
      this.addEventListener('signalingstatechange', () => { firstGeneration ??= generation(); });
      window.relayProbe = () => ({
        renewed: Date.now() >= firstExpiry * 1000 && expiry() * 1000 > Date.now(),
        restarted: !!firstGeneration && !!generation() && generation() !== firstGeneration
          && this.connectionState === 'connected' && this.signalingState === 'stable',
      });
    }
  };
}

const relay = process.env.CLARITY_FORCE_RELAY === '1';
const rotate = process.env.CLARITY_TEST_ROTATION === '1';
const path = relay ? 'relay' : 'direct';
test.describe('ICE connectivity', () => {
  test.skip(!relay && !rotate, 'Run with the documented coturn or direct credential rotation setup.');

  test(`selects a ${path} path and carries video with temporary credentials`, async ({ browser, page, baseURL }) => {
    test.setTimeout(100_000);
    await page.addInitScript(monitorRelay, relay);
    await page.addInitScript(() => {
      window.sessionStorage.setItem('clarity:test:synthetic-capture', 'enabled');
    });
    await page.goto('/welcome');
    await page.getByRole('button', { name: 'Open room' }).click();
    await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Share my screen' }).click();
    await expect(page.getByText("You're sharing your screen", { exact: true })).toBeVisible();

    const roomId = new URL(page.url()).pathname.split('/').at(-1);
    if (!roomId) throw new Error('Presenter room id is missing.');
    const storedInvite = await page.evaluate((id) =>
      window.sessionStorage.getItem(`clarity:room:${id}:viewer-url`), roomId);
    if (!storedInvite) throw new Error('Viewer invitation is missing.');
    const invite = new URL(storedInvite);
    const testOrigin = new URL(baseURL ?? 'http://127.0.0.1:5173');
    invite.protocol = testOrigin.protocol;
    invite.host = testOrigin.host;

    const viewerContext = await browser.newContext();
    await viewerContext.addInitScript(monitorRelay, relay);
    const viewer = await viewerContext.newPage();
    await viewer.goto(invite.toString());
    await viewer.waitForLoadState('domcontentloaded');
    const nameField = viewer.getByLabel('Display name optional');
    if (await nameField.count()) {
      await nameField.fill('Relay Viewer');
      await viewer.getByRole('button', { name: 'Join room' }).click();
    }

    await expect.poll(async () => viewer.locator('video').evaluate((video) => {
      const element = video as HTMLVideoElement;
      return element.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && element.videoWidth > 0;
    }), { timeout: 25_000 }).toBe(true);
    await viewer.locator('.viewer-controls-zone').hover();
    await viewer.getByRole('button', { name: 'Diagnostics' }).click();
    const badge = viewer.locator(`.room-diag__badge--${path}`);
    await expect(badge).toHaveText(path, { timeout: 15_000 });
    await page.getByRole('tab', { name: 'Room', exact: true }).click();
    const relayViewer = page.locator('.peer-card').first();
    await relayViewer.getByText('Connection details', { exact: true }).click();
    const presenterPath = relayViewer.getByText(relay ? 'TURN relay' : 'Direct', { exact: true });
    await expect(presenterPath).toBeVisible();

    if (rotate) {
      await Promise.all([page, viewer].map((peer) =>
        expect.poll(() => peer.evaluate(() => window.relayProbe().renewed), { timeout: 30_000 }).toBe(true)));
      await relayViewer.getByRole('button', { name: 'Restart ICE' }).click();
      await Promise.all([page, viewer].map((peer) =>
        expect.poll(() => peer.evaluate(() => window.relayProbe().restarted), { timeout: 20_000 }).toBe(true)));
      const frames = () => viewer.locator('video').evaluate((video) =>
        (video as HTMLVideoElement).getVideoPlaybackQuality().totalVideoFrames);
      await expect.poll(frames, { timeout: 10_000 }).toBeGreaterThan(await frames());
      await expect(presenterPath).toBeVisible();
      await expect(badge).toHaveText(path);
    }

    await viewerContext.close();
  });
});
