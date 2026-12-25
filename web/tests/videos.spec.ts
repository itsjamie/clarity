import { createGroup, goHome, invite, joinGroup, openCreator, sendButton, messages, start } from './groups-helper';
import { expect, test, type Locator, type Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';

// Videos and recordings of the screen, from the message box to the player of a friend.

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off', launchOptions: { args: ['--mute-audio'] } });

type ScreenWindow = Window & { show: () => MediaStream; shown: MediaStreamTrack[] };

/** Stands in for the picker of the browser. The screen is red for two seconds,
 * and blue from then on. */
async function standIn(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as ScreenWindow;
    w.shown = [];
    w.show = () => {
      const canvas = document.createElement('canvas');
      canvas.width = 640;
      canvas.height = 360;
      const pen = canvas.getContext('2d', { alpha: false })!;
      const stream = canvas.captureStream(30);
      const start = performance.now();
      const timer = setInterval(() => {
        if (!stream.active) return clearInterval(timer);
        const time = performance.now() - start;
        pen.fillStyle = time < 2_000 ? 'red' : 'blue';
        pen.fillRect(0, 0, 640, 360);
        pen.fillStyle = 'white';
        pen.fillRect(600, time % 300, 20, 20);
      }, 33);
      w.shown.push(...stream.getTracks());
      return stream;
    };
    navigator.mediaDevices.getDisplayMedia = () => Promise.resolve(w.show());
  });
}
const sees = (page: Page) => page.evaluate(() => (window as unknown as ScreenWindow).shown.some(({ readyState }) => readyState === 'live'));

const bar = (page: Page) => page.getByRole('complementary', { name: 'Screen recording' });
const look = (page: Page) => page.getByRole('dialog', { name: 'Your recording' });

/** Records for a second or more. */
async function record(page: Page) {
  await page.getByRole('button', { name: 'Attach or record', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Record your screen', exact: true }).click();
  await page.getByRole('dialog', { name: 'Record your screen' }).getByRole('button', { name: 'Choose a screen' }).click();
  await expect(bar(page).getByRole('timer')).toHaveText(/^0:0[1-9]$/, { timeout: 10_000 });
}

/** The color of the picture that a player shows. */
const colorOf = (player: Locator) => player.locator('video').evaluate((video: HTMLVideoElement) => {
  const pen = document.createElement('canvas').getContext('2d')!;
  pen.drawImage(video, 0, 0, 1, 1);
  const [red = 0, , blue = 0] = pen.getImageData(0, 0, 1, 1).data;
  return red > blue ? 'red' : 'blue';
});

/** A group with a friend in it, who sees how many files come to them. */
async function together(page: Page, friend: Page) {
  const files: string[] = [];
  friend.on('websocket', socket => { if (socket.url().includes('transfer=1')) files.push(socket.url()); });
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  await start(friend, 'Mara');
  await joinGroup(friend, await invite(page, group));
  return files;
}

test('a recording of the screen is for nobody else before Send, and then a friend can go to any place in it', async ({ page, browser, baseURL }) => {
  await standIn(page);
  const friend = await browser.newPage({ baseURL });
  try {
    await together(page, friend);
    await record(page);
    // It goes on over every page.
    await goHome(page);
    await expect(bar(page).getByRole('timer')).toHaveText(/^0:0[4-9]$/, { timeout: 10_000 });
    expect(await sees(page)).toBe(true);
    await bar(page).getByRole('button', { name: 'Stop' }).click();
    await expect(look(page)).toBeVisible();
    await expect(bar(page)).toHaveCount(0);
    expect(await sees(page)).toBe(false);
    await expect(messages(friend).getByRole('article')).toHaveCount(0);

    await look(page).getByRole('button', { name: 'Send to #general' }).click();
    const video = messages(friend).getByRole('figure', { name: 'Screen recording.webm' });
    await video.getByRole('button', { name: /^Play Screen recording\.webm, 0:0[4-9], / }).click();
    await expect(video.getByRole('button', { name: 'Pause' })).toBeVisible();
    // The file says how long it is. One that comes from a recorder does not.
    expect(await video.locator('video').evaluate((element: HTMLVideoElement) => element.duration)).toBeGreaterThan(3.5);
    const position = video.getByRole('slider', { name: 'Position' });
    await position.fill('3.5');
    await expect.poll(() => colorOf(video)).toBe('blue');
    await position.press('Home');
    await expect.poll(() => colorOf(video)).toBe('red');
  } finally {
    await friend.close();
  }
});

test('a recording that the browser ends is there to look at, and Discard leaves nothing of it', async ({ page }) => {
  await standIn(page);
  await openCreator(page);
  await createGroup(page, randomUUID());
  await record(page);
  await page.evaluate(() => {
    const [track] = (window as unknown as ScreenWindow).shown;
    track!.stop();
    track!.dispatchEvent(new Event('ended'));
  });
  await look(page).getByRole('button', { name: 'Discard' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(messages(page).getByRole('article')).toHaveCount(0);
  // The message box is as it was.
  await expect(sendButton(messages(page))).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Attach or record', exact: true })).toBeEnabled();
});

test('a video keeps its place, and only its still comes before someone wants to see it', async ({ page, browser, baseURL }) => {
  await standIn(page);
  const friend = await browser.newPage({ baseURL });
  try {
    const files = await together(page, friend);
    // One from another app, which wrote neither its length nor an index.
    const film = await page.evaluate(async () => {
      const stream = (window as unknown as ScreenWindow).show();
      const recorder = new MediaRecorder(stream, { mimeType: 'video/webm;codecs=vp8' });
      const parts: Blob[] = [];
      recorder.ondataavailable = ({ data }) => parts.push(data);
      recorder.start();
      await new Promise(resolve => setTimeout(resolve, 2_500));
      await new Promise(resolve => { recorder.onstop = resolve; recorder.stop(); });
      stream.getTracks().forEach(track => track.stop());
      return [...new Uint8Array(await new Blob(parts).arrayBuffer())];
    });
    await page.locator('input[type=file]').setInputFiles({ name: 'Ferry.webm', mimeType: 'video/webm', buffer: Buffer.from(film) });
    await sendButton(messages(page)).click();
    const video = messages(friend).getByRole('figure', { name: 'Ferry.webm' });
    const press = video.getByRole('button', { name: /^Play Ferry\.webm, 0:0[2-9], / });
    await expect(press).toBeVisible();
    await expect.poll(() => files.length).toBe(1);
    const place = await video.boundingBox();
    await press.click();
    await expect(video.getByRole('button', { name: 'Pause' })).toBeVisible();
    expect(files).toHaveLength(2);
    expect(await video.boundingBox()).toEqual(place);
    expect(place!.width / place!.height).toBeCloseTo(16 / 9, 1);
  } finally {
    await friend.close();
  }
});
