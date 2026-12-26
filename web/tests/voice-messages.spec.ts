import { addChannel, channelRow, createGroup, goHome, invite, joinGroup, openCreator, start } from './groups-helper';
import { liveMics, observeVoice } from './voice-helper';
import { expect, test, type Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';

// Voice messages, from a microphone that beeps to the player of a friend.

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({
  video: 'off', trace: 'off',
  launchOptions: { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', '--mute-audio'] },
});

const recorder = (page: Page) => page.getByRole('group', { name: 'Voice message', exact: true });
const cards = (page: Page) => page.getByRole('article').getByRole('group', { name: /^Voice message \(\d+:\d\d\)$/ });

/** Records until this time shows. */
async function record(page: Page, time = '0:01') {
  const item = page.getByRole('menuitem', { name: 'Record a voice message', exact: true });
  await expect(async () => {
    // Right after "Cancel", which stands in the same place, it is taken for a second press.
    await page.getByRole('button', { name: 'Attach or record', exact: true }).click();
    await expect(item).toBeVisible({ timeout: 500 });
  }).toPass();
  await item.click();
  await expect(recorder(page).getByRole('timer')).toHaveText(time, { timeout: 12_000 });
}

test('the microphone is open only while someone records', async ({ page }) => {
  await observeVoice(page);
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  await addChannel(page, group, 'news');
  const press = (name: string) => recorder(page).getByRole('button', { name, exact: true }).click();
  const members = page.getByRole('button', { name: 'Members', exact: true });
  const ends: Record<string, () => Promise<void>> = {
    stop: () => press('Stop'),
    cancel: () => press('Cancel'),
    escape: () => page.keyboard.press('Escape'),
    send: () => page.keyboard.press('Enter'),
    sendAfterClick: async () => {
      await channelRow(page, group, 'news').click();
      await page.keyboard.press('Enter');
    },
  };
  for (const [way, end] of Object.entries(ends)) {
    await record(page);
    expect(await liveMics(page), 'before ' + way).toBe(1);
    await end();
    await expect.poll(() => liveMics(page), way).toBe(0);
    if (way === 'stop') await press('Cancel');
  }
  await expect(cards(page)).toHaveCount(2);

  // Nobody sees the red dot anymore. What was said until then waits in its channel.
  const leaves: Record<string, [leave: () => Promise<unknown>, back: () => Promise<unknown>]> = {
    channel: [() => channelRow(page, group, 'general').click(), () => channelRow(page, group, 'news').click()],
    page: [() => goHome(page), () => page.goBack()],
    dialog: [() => page.getByRole('button', { name: 'Add a text channel', exact: true }).click(), () => page.keyboard.press('Escape')],
    // In a smaller window it lies over the conversation.
    members: [() => members.click(), () => page.keyboard.press('Escape')],
  };
  for (const [way, [leave, back]] of Object.entries(leaves)) {
    if (way === 'members') await page.setViewportSize({ width: 1000, height: 720 });
    await record(page);
    await leave();
    await expect.poll(() => liveMics(page), way).toBe(0);
    await back();
    await expect(page.getByText('The recording stopped when you left.'), way).toBeVisible();
    await press('Cancel');
  }
});

test('a finger scrolls past a voice message without a sound, and a panel over the recorder ends the recording', async ({ browser, baseURL }) => {
  const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 390, height: 844 } });
  try {
    await observeVoice(phone);
    await openCreator(phone);
    await createGroup(phone, randomUUID());
    await record(phone, '0:04');
    await phone.getByRole('button', { name: 'Send', exact: true }).tap();
    const touch = await phone.context().newCDPSession(phone);
    const finger = (type: 'touchStart' | 'touchMove' | 'touchEnd', ...touchPoints: { x: number; y: number }[]) =>
      touch.send('Input.dispatchTouchEvent', { type, touchPoints });
    const button = (name: string) => cards(phone).getByRole('button', { name, exact: true });
    const { x, y, width, height } = (await cards(phone).getByRole('slider', { name: 'Position' }).boundingBox())!;
    const middle = { x: x + width / 2, y: y + height / 2 };
    await finger('touchStart', middle);
    for (let up = 15; up <= 90; up += 15) await finger('touchMove', { x: middle.x + up / 5, y: middle.y - up });
    await finger('touchEnd');
    await phone.waitForTimeout(300);
    // Right now, because one that played would soon be over.
    expect(await button('Play').isVisible()).toBe(true);
    await finger('touchStart', middle);
    await finger('touchEnd');
    await expect(button('Pause')).toBeVisible();

    // On its side, the panel leaves no room for the message box.
    await phone.setViewportSize({ width: 844, height: 390 });
    await record(phone);
    const message = (await phone.getByRole('article').boundingBox())!;
    await finger('touchStart', { x: message.x + message.width - 20, y: message.y + 10 });
    await phone.waitForTimeout(700);
    await finger('touchEnd');
    expect(await liveMics(phone)).toBe(1);
    await phone.getByRole('menuitem', { name: 'Add reaction', exact: true }).tap();
    await expect(recorder(phone)).toBeHidden();
    await expect.poll(() => liveMics(phone)).toBe(0);
    await phone.keyboard.press('Escape');
    await expect(phone.getByText('The recording stopped when you left.')).toBeVisible();
  } finally {
    await phone.close();
  }
});

test('a friend hears a voice message from any place in it', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  const friend = await browser.newPage({ baseURL });
  try {
    await friend.addInitScript(() => {
      const w = window as unknown as { sound: HTMLAudioElement };
      window.Audio = class extends Audio {
        constructor() {
          super();
          w.sound = this;
        }
      };
    });
    await start(friend, 'Mara');
    await joinGroup(friend, await invite(page, group));
    await record(page, '0:06');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    const card = cards(friend);
    await card.getByRole('button', { name: 'Play', exact: true }).click();
    const place = card.getByRole('slider', { name: 'Position' });
    await expect(place).toHaveAttribute('aria-valuetext', /^0:01 of 0:0[67]$/);
    const sound = () => friend.evaluate(() => {
      const { duration, currentTime, paused } = (window as unknown as { sound: HTMLAudioElement }).sound;
      return { duration, currentTime, paused };
    });
    // The file says how long it is. One that comes from a recorder does not.
    expect((await sound()).duration).toBeGreaterThan(6);
    expect((await sound()).duration).toBeLessThan(7.5);
    await place.press('ArrowLeft');
    expect((await sound()).currentTime).toBeLessThan(1);
    await place.press('ArrowRight');
    expect((await sound()).currentTime).toBeGreaterThanOrEqual(5);
    // At its end it waits at the start.
    await expect(card.getByRole('button', { name: 'Play', exact: true })).toBeVisible();
    expect(await sound()).toMatchObject({ currentTime: 0, paused: true });
  } finally {
    await friend.close();
  }
});
