import { expect, test, type Page, type WebSocketRoute } from '@playwright/test';

const relay = process.env.CLARITY_FORCE_RELAY === '1';
const duration = Number(process.env.CLARITY_MESH_SECONDS ?? 20);

declare global {
  interface Window {
    captureTrack: MediaStreamTrack;
  }
}

async function present(page: Page, baseURL: string): Promise<string> {
  await page.addInitScript((forceRelay) => {
    if (forceRelay) sessionStorage.setItem('clarity:test:force-relay', 'enabled');
    sessionStorage.setItem('clarity:test:synthetic-capture', 'enabled');
    const capture = Reflect.get(HTMLCanvasElement.prototype, 'captureStream');
    HTMLCanvasElement.prototype.captureStream = function (fps) {
      const stream = capture.call(this, fps);
      window.captureTrack = stream.getVideoTracks()[0]!;
      return stream;
    };
  }, relay);
  await page.goto('/welcome');
  await page.getByRole('button', { name: 'Open room' }).click();
  await page.getByRole('button', { name: 'Share my screen' }).click();
  await expect(page.getByText("You're sharing your screen", { exact: true })).toBeVisible();
  const url = await page.evaluate(() => {
    const id = location.pathname.split('/').at(-1);
    return sessionStorage.getItem(`clarity:room:${id}:viewer-url`);
  });
  if (!url) throw new Error('Viewer invitation missing');
  const invite = new URL(url);
  invite.host = new URL(baseURL).host;
  return invite.href;
}

async function watch(viewer: Page, invite: string): Promise<void> {
  if (relay) await viewer.addInitScript(() => sessionStorage.setItem('clarity:test:force-relay', 'enabled'));
  await viewer.goto(invite);
  await expect(viewer.locator('video')).toBeVisible({ timeout: 30_000 });
  await expect.poll(() => frames(viewer), { timeout: 30_000 }).toBeGreaterThan(1);
}

function frames(viewer: Page): Promise<number> {
  return viewer.locator('video').evaluate((video) => (video as HTMLVideoElement).getVideoPlaybackQuality().totalVideoFrames);
}

async function progresses(viewer: Page): Promise<void> {
  const before = await frames(viewer);
  await expect.poll(() => frames(viewer), { timeout: 15_000 }).toBeGreaterThan(before);
}

// Only the signaling path is interrupted. The established media connection
// remains available until the clients enforce their local deadlines.
async function interceptSignaling(page: Page): Promise<() => Promise<void>> {
  let active: WebSocketRoute | undefined;
  let down = false;
  await page.routeWebSocket('**/api/v1/ws', async (socket) => {
    if (down) return socket.close();
    active = socket;
    socket.connectToServer();
  });
  return async () => {
    down = true;
    if (!active) throw new Error('No signaling socket to interrupt');
    await active.close();
  };
}

test('expires live capture and playback while both signaling sockets are down', async ({ page, browser, baseURL }) => {
  test.setTimeout(45_000);
  const viewer = await browser.newPage();
  try {
    await page.route('**/api/v1/rooms', (route) => route.continue({
      postData: { maximumViewers: 1, accessPolicy: 'public', expiresInSeconds: 18 },
    }));
    const stopPresenter = await interceptSignaling(page);
    const stopViewer = await interceptSignaling(viewer);
    const invite = await present(page, baseURL!);
    await watch(viewer, invite);
    await Promise.all([stopPresenter(), stopViewer()]);
    await expect(page.getByText(/Reconnecting to the room/u)).toBeVisible();
    await progresses(viewer);
    await expect(page.getByRole('heading', { name: 'This room has ended' })).toBeVisible({ timeout: 22_000 });
    await expect(viewer.getByText('This room expired', { exact: true })).toBeVisible();
    expect(await page.evaluate(() => window.captureTrack.readyState)).toBe('ended');
    await expect(viewer.locator('video')).toHaveCount(0);
  } finally {
    await viewer.close();
  }
});

test('ten viewers keep decoding while one degrades and leaves', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_MESH !== '1', 'Opt in on a host with capacity for ten video decoders.');
  expect(Number.isInteger(duration) && duration >= 1 && duration <= 28_500).toBe(true);
  test.setTimeout(240_000 + duration * 1000);
  const viewers: Page[] = [];
  try {
    await page.route('**/api/v1/rooms', (route) => route.continue({
      postData: { maximumViewers: 10, accessPolicy: 'public', expiresInSeconds: duration + 300 },
    }));
    const invite = await present(page, baseURL!);
    for (let i = 0; i < 10; i++) {
      const viewer = await browser.newPage();
      viewers.push(viewer);
      await watch(viewer, invite);
    }
    await page.getByRole('tab', { name: 'Room', exact: true }).click();
    await expect(page.locator('.peer-card')).toHaveCount(10);
    const paths = page.locator('.peer-card').getByText(relay ? 'TURN relay' : 'Direct', { exact: true });
    await expect(paths).toHaveCount(10, { timeout: 20_000 });
    const until = Date.now() + duration * 1000;
    do {
      await Promise.all(viewers.map(progresses));
      await new Promise((resolve) => setTimeout(resolve, 1000));
    } while (Date.now() < until);
    const [slow, ...healthy] = viewers;
    const cdp = await slow!.context().newCDPSession(slow!);
    await cdp.send('Network.emulateNetworkConditions', {
      offline: false, latency: 350, downloadThroughput: 65_536, uploadThroughput: 65_536, packetLoss: 30,
    });
    for (let sample = 0; sample < 3; sample++) await Promise.all(healthy.map(progresses));
    await slow!.close();
    await Promise.all(healthy.map(progresses));
    expect(await page.evaluate(() => window.captureTrack.readyState)).toBe('live');
  } finally {
    await Promise.all(viewers.map((viewer) => viewer.close()));
  }
});
