import { expect, type Locator, type Page } from '@playwright/test';

/** Shares a drawn picture, because nobody is there to answer the browser's picker. */
export async function enableSyntheticCapture(page: Page): Promise<void> {
  await page.addInitScript(() => {
    window.sessionStorage.setItem('clarity:test:synthetic-capture', 'enabled');
  });
}

/** Opens a room from the page for people without an identity. */
export async function openRoom(page: Page, { askFirst = false } = {}): Promise<void> {
  await page.goto('/welcome');
  if (askFirst) await page.getByRole('radio', { name: 'Ask me first' }).check();
  await page.getByRole('button', { name: 'Create room' }).click();
  await expect(roomState(page)).toHaveText('Not sharing');
}

/** What the header of a room says is going on. */
export function roomState(page: Page): Locator {
  return page.locator('.room-meta').getByRole('status');
}

export async function shareScreen(presenter: Page): Promise<void> {
  await presenter.getByRole('button', { name: 'Share screen' }).click();
  await expectSharing(presenter);
}

export async function expectSharing(presenter: Page): Promise<void> {
  await expect(roomState(presenter)).toContainText('LIVE');
  await expect(roomState(presenter)).toContainText('Sharing your screen');
}

/** The room's link, on the address this test uses. */
export async function viewerInvite(presenter: Page, baseURL: string | undefined): Promise<string> {
  const stored = await presenter.evaluate(() =>
    sessionStorage.getItem(`clarity:room:${location.pathname.split('/').at(-1)}:viewer-url`));
  if (!stored || !baseURL) throw new Error('Viewer invitation or base URL missing');
  const invite = new URL(stored);
  const { protocol, host } = new URL(baseURL);
  invite.protocol = protocol;
  invite.host = host;
  return invite.href;
}

/** Asks to come in under this name. */
export async function askToJoin(viewer: Page, name: string): Promise<void> {
  await viewer.getByLabel('Your name').fill(name);
  await viewer.getByRole('button', { name: 'Join room' }).click();
}

export function joinRequests(presenter: Page): Locator {
  return presenter.getByRole('region', { name: 'Join requests' });
}

export async function letIn(presenter: Page, name: string): Promise<void> {
  await joinRequests(presenter).getByRole('button', { name: `Let in ${name}` }).click();
}

/** What the stage says while there is no picture. */
export function stageMessage(page: Page, title: string): Locator {
  return page.getByRole('main').getByRole('heading', { name: title, exact: true });
}

/** The viewer's page calls the picture live, and the browser has a frame of it. */
export async function expectWatching(viewer: Page, timeout = 15_000): Promise<void> {
  await expect(roomState(viewer)).toHaveText('LIVE', { timeout });
  await expect.poll(() => viewer.locator('video').evaluate((video: HTMLVideoElement) =>
    video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && video.videoWidth > 0)).toBe(true);
}

/** Goes to a page of the side panel. On a middling window its button comes first. */
export async function openTab(page: Page, name: 'Chat' | 'People' | 'Stats'): Promise<Locator> {
  const panel = page.getByRole('complementary', { name: 'Room panel' });
  if (await panel.count() === 0) await page.getByRole('button', { name: 'Chat' }).click();
  await panel.getByRole('tab', { name }).click();
  return panel;
}

/** One measured value in Stats. */
export function statValue(scope: Page | Locator, name: string): Locator {
  return scope.locator('.stat-rows > div').filter({ hasText: new RegExp('^' + name, 'u') }).locator('dd');
}

/** Picks from the menu at the end of the header. */
export async function choose(presenter: Page, item: 'Access' | 'Room details' | 'Leave room' | 'Close room') {
  await presenter.getByRole('button', { name: 'More', exact: true }).click();
  await presenter.getByRole('menuitem', { name: item }).click();
}

/** Closes the room for everyone, through the question first. */
export async function closeRoom(presenter: Page): Promise<void> {
  await choose(presenter, 'Close room');
  const question = presenter.getByRole('dialog', { name: 'Close this room?' });
  await expect(question.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await question.getByRole('button', { name: 'Close room' }).click();
  await expect(stageMessage(presenter, 'This room has ended')).toBeVisible();
}
