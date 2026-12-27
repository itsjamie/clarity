import { expect, test, type Page, type WebSocketRoute } from '@playwright/test';

import { openRoom, openTab, roomState, shareScreen, stageMessage, statValue, viewerInvite } from './rooms';

const relay = process.env.CLARITY_FORCE_RELAY === '1';
const duration = Number(process.env.CLARITY_MESH_SECONDS ?? 20);

declare global {
  interface Window {
    captureTrack: MediaStreamTrack;
    connections: RTCPeerConnection[];
  }
}

async function present(page: Page, baseURL: string | undefined): Promise<string> {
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
  await openRoom(page);
  await shareScreen(page);
  return viewerInvite(page, baseURL);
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
    const invite = await present(page, baseURL);
    await watch(viewer, invite);
    await expect(roomState(viewer)).toHaveText('LIVE');
    await Promise.all([stopPresenter(), stopViewer()]);
    await expect(page.getByText('Can’t reach the server. Trying again… Whoever is watching still sees your screen.'))
      .toBeVisible();
    await progresses(viewer);
    await expect(viewer.getByText('Can’t reach the server. Trying again… You can keep watching.')).toBeVisible();
    // It comes back by itself, so there is nothing to press, and nothing calls itself live.
    await expect(viewer.getByRole('button', { name: 'Try again' })).toHaveCount(0);
    await expect(roomState(viewer)).toHaveText('');
    await expect(roomState(page)).toHaveText('Sharing your screen');
    await expect(stageMessage(page, 'This room’s time is up')).toBeVisible({ timeout: 22_000 });
    await expect(stageMessage(viewer, 'This room’s time is up')).toBeVisible();
    expect(await page.evaluate(() => window.captureTrack.readyState)).toBe('ended');
    await expect(viewer.locator('video')).toHaveCount(0);
  } finally {
    await viewer.close();
  }
});

/** Remembers every connection of the page, to end them the way Chrome does. */
async function rememberConnections(page: Page): Promise<void> {
  await page.addInitScript(() => {
    window.connections = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(configuration?: RTCConfiguration) {
        super(configuration);
        window.connections.push(this);
      }
    };
  });
}

/**
 * Chrome closes every connection when the computer goes to sleep, and says so
 * with this one event only. After a short sleep the socket still works.
 */
async function sleepBriefly(page: Page): Promise<void> {
  const closed = await page.evaluate(() => window.connections
    .filter((connection) => connection.signalingState !== 'closed')
    .map((connection) => {
      connection.close();
      return connection.dispatchEvent(new Event('signalingstatechange'));
    }).length);
  expect(closed).toBe(1);
}

function connections(page: Page): Promise<number> {
  return page.evaluate(() => window.connections.length);
}

test('a guest screen has no media connection until someone watches or after they leave', async ({ page, browser, baseURL }) => {
  const viewer = await browser.newPage();
  try {
    await rememberConnections(page);
    const invite = await present(page, baseURL);
    expect(await connections(page)).toBe(0);
    await watch(viewer, invite);
    expect(await connections(page)).toBe(1);
    await viewer.getByRole('button', { name: 'Leave room' }).click();
    await expect.poll(() => page.evaluate(() =>
      window.connections.every(pc => pc.signalingState === 'closed'))).toBe(true);
    expect(await page.evaluate(() => window.captureTrack.readyState)).toBe('live');
  } finally {
    await viewer.close();
  }
});

test('the picture comes back after the computer of the presenter or a viewer slept', async ({ page, browser, baseURL }) => {
  const viewer = await browser.newPage();
  try {
    await rememberConnections(page);
    await rememberConnections(viewer);
    await watch(viewer, await present(page, baseURL));
    await expect(roomState(viewer)).toHaveText('LIVE');

    for (const sleeper of [page, viewer]) {
      const before = await connections(viewer);
      await sleepBriefly(sleeper);
      await expect.poll(() => connections(viewer), { timeout: 15_000 }).toBe(before + 1);
      await expect(roomState(viewer)).toHaveText('LIVE', { timeout: 15_000 });
      await progresses(viewer);
    }
    await expect(roomState(page)).toContainText('Guest is watching');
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
    const invite = await present(page, baseURL);
    for (let i = 0; i < 10; i++) {
      const viewer = await browser.newPage();
      viewers.push(viewer);
      await watch(viewer, invite);
    }
    await expect((await openTab(page, 'People')).locator('.viewer-connection')).toHaveCount(10);
    const paths = statValue(await openTab(page, 'Stats'), 'Connection')
      .getByText(relay ? 'Through the server' : 'Direct', { exact: true });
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
