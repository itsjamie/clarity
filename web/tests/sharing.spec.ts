import { expect, test, type Browser, type BrowserContext, type Locator, type Page } from '@playwright/test';

interface ViewerHarness {
  context: BrowserContext;
  page: Page;
  name: string;
}

test.describe('Clarity Share browser mesh', () => {
  test('admits a selected friend after mutual contact confirmation', async ({ browser, page, baseURL }) => {
    const friend = await browser.newPage({ baseURL });
    try {
      await enableSyntheticCapture(page);
      for (const client of [page, friend]) {
        await client.goto('/');
        await client.getByLabel('Display name').fill(client === friend ? 'Viewer' : 'Host');
        await client.getByRole('button', { name: 'Create my identity' }).click();
        await expect(client.getByRole('link', { name: /Add a friend/u }).first()).toBeVisible();
        await client.goto('/friends');
      }
      const code = friend.locator('.friends-code');
      await expect(code).toHaveText(/^clr-/iu);
      await page.getByLabel('Friend code', { exact: true }).fill(await code.innerText());
      await page.getByPlaceholder('e.g. Mara').fill('Test contact');
      await page.getByRole('button', { name: 'Add friend', exact: true }).click();
      await friend.getByRole('button', { name: 'Accept', exact: true }).click();
      await expect(page.getByLabel('Your friends').getByText('Test contact')).toBeVisible();
      await page.goto('/welcome');
      await page.getByRole('button', { name: /Friends only/u }).click();
      await page.getByRole('checkbox', { name: /Test contact/u }).check();
      await page.getByRole('button', { name: 'Open room' }).click();
      await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
      await page.getByRole('button', { name: 'Share my screen' }).click();
      await friend.goto(await viewerInvite(page, baseURL ?? 'http://127.0.0.1:5173'));
      await friend.getByRole('button', { name: 'Join room' }).click();
      await expect(friend.locator('.shared-video')).toBeVisible({ timeout: 15_000 });
      await expectViewerLive(friend);
      await expect(page.locator('.join-prompt')).toHaveCount(0);
    } finally {
      await friend.close();
    }
  });

  test('keeps navigation, room actions and blocked clipboard recovery usable on small screens', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await enableSyntheticCapture(page);
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'clipboard', {
        value: { writeText: () => Promise.reject(new Error('Blocked by browser')) },
      });
    });
    await page.goto('/');
    await page.getByRole('button', { name: 'Create my identity' }).click();
    const nav = page.getByRole('navigation', { name: 'Main navigation' });
    for (const name of ['Friends', 'Settings', 'Home']) {
      const link = nav.getByRole('link', { name });
      await link.click();
      await expect(link).toHaveAttribute('aria-current', 'page');
      if (name === 'Settings') {
        const server = page.getByLabel('Signaling server');
        await expect(server).toHaveValue(new URL(page.url()).origin);
        await expect(server).not.toBeEditable();
        await page.getByLabel('Preferred codec').selectOption('VP8');
        await page.getByLabel('Quality control').selectOption('fixed');
      }
    }
    const create = page.getByRole('main').getByRole('button', { name: 'Create room' });
    await create.click();
    const modal = page.getByRole('dialog', { name: 'Create a room' });
    await expect(modal).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(create).toBeFocused();
    await create.click();
    await expect(modal.getByRole('button', { name: 'Open room' })).toBeInViewport({ ratio: 1 });
    await modal.getByRole('button', { name: 'Open room' }).click();
    await expect(page.getByLabel('Codec')).toHaveValue('VP8');
    await expect(page.getByLabel('Quality control')).toHaveValue('fixed');
    await page.getByRole('button', { name: 'Share my screen' }).click();
    await expect(page.getByRole('button', { name: 'Stop sharing' })).toBeVisible();
    await page.getByRole('button', { name: 'Copy invite' }).click();
    const field = page.getByLabel('Clipboard blocked', { exact: false });
    await expect(field).toHaveValue(/\/r\/.+#.+/u);
    await field.click();
    expect(await field.evaluate((node: HTMLInputElement) =>
      node.selectionStart === 0 && node.selectionEnd === node.value.length)).toBe(true);
    await page.getByRole('button', { name: 'Done' }).click();
    await expect(field).toHaveCount(0);
    const chat = page.getByRole('tab', { name: 'Chat' });
    await chat.focus();
    await page.keyboard.press('ArrowRight');
    await expect(page.getByRole('tab', { name: 'Diagnostics' })).toBeFocused();
    await page.keyboard.press('End');
    await expect(page.getByRole('tab', { name: 'Room', exact: true })).toHaveAttribute('aria-selected', 'true');
    await page.evaluate(() => window.scrollTo(0, 0));
    for (const width of [320, 390, 768, 1024, 1200]) {
      await page.setViewportSize({ width, height: 760 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await expect(page.getByRole('button', { name: 'Close room', exact: true })).toBeInViewport({ ratio: 1 });
    }
    await page.getByRole('button', { name: 'Close room', exact: true }).click();
    await page.getByRole('button', { name: 'Close room now' }).click();
    await expect(page.getByRole('heading', { name: 'This room has ended' })).toBeVisible();
  });

  test('defaults to public admission and connects an invited viewer without approval', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await expect(page.getByRole('button', { name: /Anyone with the link/u })).toHaveAttribute('aria-pressed', 'true');
    const creationLimit = page.getByRole('spinbutton', { name: /Viewer limit/u });
    await expect(creationLimit).toHaveValue('10');
    await expect(creationLimit).toBeDisabled();
    await page.getByRole('button', { name: 'Open room' }).click();
    await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
    await openRoomTab(page);
    await expect(page.getByText(/Public link · Expires in/u)).toBeVisible();
    await page.getByRole('button', { name: 'Share my screen' }).click();

    const toolbarBounds = await page.locator('.presenter-stage__toolbar').boundingBox();
    const changeSourceBounds = await page.getByRole('button', { name: 'Change source' }).boundingBox();
    const codecBounds = await page.getByLabel('Codec').boundingBox();
    expect(toolbarBounds).not.toBeNull();
    expect(changeSourceBounds).not.toBeNull();
    expect(codecBounds).not.toBeNull();
    expect(changeSourceBounds!.x + changeSourceBounds!.width)
      .toBeLessThanOrEqual(toolbarBounds!.x + toolbarBounds!.width + 0.5);
    expect(Math.abs(changeSourceBounds!.height - codecBounds!.height)).toBeLessThanOrEqual(1);

    const invite = await viewerInvite(page, baseURL ?? 'http://127.0.0.1:5173');
    const viewer = await joinViewer(browser, invite, 'Public Viewer', false);
    await expectViewerLive(viewer.page);
    await expect(page.getByText(/received your video/u)).toBeVisible();
    await expect(page.locator('.room-header__meta')).not.toContainText('waiting');
    const video = viewer.page.locator('.shared-video');
    await video.click();
    await expect(viewer.page.locator('.video-viewport')).toHaveClass(/video-viewport--pixel/u);
    await viewer.page.getByRole('tab', { name: 'Chat' }).focus();
    await viewer.page.keyboard.press('f');
    await expect(viewer.page.locator('.video-viewport')).toHaveClass(/video-viewport--fit/u);
    await video.click({ modifiers: ['Shift'] });
    await expect(page.locator('.viewer-pointer')).toBeVisible();
    await expect(viewer.page.locator('.viewer-pointer')).toBeVisible();
    const bounds = await video.boundingBox();
    if (!bounds) throw new Error('Missing viewport');
    await viewer.page.keyboard.down('Shift');
    await viewer.page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
    await viewer.page.mouse.down();
    for (let i = 1; i <= 6; i++) {
      await viewer.page.waitForTimeout(95);
      await viewer.page.mouse.move(bounds.x + bounds.width / 2 + 8 * i, bounds.y + bounds.height / 2 + 4 * i);
    }
    await viewer.page.mouse.up();
    await viewer.page.keyboard.up('Shift');
    await expect(page.locator('.presenter-stage__preview polyline')).toHaveCount(1);
    await expect(viewer.page.locator('.video-viewport polyline')).toHaveCount(1);
    await page.getByRole('button', { name: 'Pointers on' }).click();
    await expect(page.locator('.viewer-pointer')).toHaveCount(0);
    await video.click({ modifiers: ['Shift'] });
    await expect(viewer.page.locator('.viewer-pointer')).toHaveCount(0);
    await expect(page.locator('.viewer-pointer')).toHaveCount(0);
    await expect(page.getByLabel('Room limit')).toHaveValue('10');
    await expect(page.getByRole('heading', { name: "Who's watching" })).toBeVisible();
    await expect(page.getByText('1 active', { exact: true })).toBeVisible();
    const publicViewerCard = page.locator('.peer-card').first();
    await expect(publicViewerCard).toBeVisible();
    await expect(publicViewerCard).toContainText('Anonymous viewer');
    await viewer.page.locator('.viewer-controls-zone').hover();
    await viewer.page.getByRole('button', { name: 'Set viewer name' }).click();
    await viewer.page.getByLabel('Name shown to presenter').fill('Public Viewer');
    await viewer.page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(viewer.page.getByRole('button', { name: 'Edit viewer name' })).toBeVisible();
    await expect(publicViewerCard).toContainText('Public Viewer');
    await expect(metricValue(publicViewerCard, 'Codec')).toContainText('video/AV1', { timeout: 10_000 });
    await expect(metricValue(publicViewerCard, 'Profile')).toHaveText('Text High');
    await viewer.page.getByRole('tab', { name: 'Diagnostics' }).click();
    await viewer.page.getByRole('button', { name: 'Data saver' }).click();
    await expect(metricValue(publicViewerCard, 'Profile')).toHaveText('Text Low', { timeout: 10_000 });
    await viewer.page.getByRole('button', { name: 'Normal', exact: true }).click();
    await expect(metricValue(publicViewerCard, 'Profile')).toHaveText('Text High', { timeout: 10_000 });
    await expect(page.getByRole('img', { name: /Upload bitrate over the last 30 seconds/u })).toBeVisible();
    await expect(page.locator('.bitrate-chart__line')).toBeVisible();
    await expect(page.locator('.pending-list')).toHaveCount(0);
    await viewer.context.close();
  });

  test('approves independent viewers, pauses and resumes sharing, removes one, and ends cleanly', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await selectApprovalRequired(page);
    await page.getByRole('button', { name: 'Open room' }).click();
    await expect(page).toHaveURL(/\/present\//u);
    await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Share my screen' }).click();
    await expect(page.getByText("You're sharing your screen", { exact: true })).toBeVisible();
    await openRoomTab(page);

    const invite = await viewerInvite(page, baseURL ?? 'http://127.0.0.1:5173');
    const first = await joinViewer(browser, invite, 'Ada Viewer');
    await approveViewer(page, 'Ada Viewer');
    await expectViewerLive(first.page);
    await expect(first.page).not.toHaveURL(/#/u);

    await first.page.locator('.viewer-controls-zone').hover();
    await expect(first.page.getByRole('toolbar', { name: 'Viewing controls' })).toBeVisible();
    await first.page.getByRole('button', { name: 'Fill', exact: true }).click();
    await expect(first.page.locator('.video-viewport')).toHaveClass(/video-viewport--fill/u);
    await first.page.getByRole('button', { name: '1:1' }).click();
    await expect(first.page.locator('.video-viewport')).toHaveClass(/video-viewport--pixel/u);
    await first.page.getByRole('button', { name: 'Zoom in' }).click();
    await expect(first.page.locator('.viewer-zoom-control output')).toHaveText('125%');
    await first.page.getByRole('button', { name: 'Fit', exact: true }).click();
    await first.page.locator('.viewer-controls-zone').hover();
    await first.page.getByRole('button', { name: 'Diagnostics' }).click();
    await expect(first.page.locator('.room-diag')).toBeVisible();
    await expect(first.page.getByRole('button', { name: 'Enter fullscreen' })).toBeVisible();

    const second = await joinViewer(browser, invite, 'Grace Viewer');
    await approveViewer(page, 'Grace Viewer');
    await expectViewerLive(second.page);
    await expectViewerLive(first.page);

    await page.getByRole('button', { name: 'Change source' }).click();
    await expect(page.getByText("You're sharing your screen", { exact: true })).toBeVisible();
    await expectViewerLive(first.page);
    await expectViewerLive(second.page);

    await page.getByRole('button', { name: 'Pause', exact: true }).click();
    await expect(page.locator('#presenter-stage-status')).toHaveText('Sharing paused');
    await expect(page.getByText('2 active', { exact: true })).toBeVisible();
    await expect(first.page.locator('.viewer-sharing-paused')).toBeVisible();
    await expect(second.page.locator('.viewer-sharing-paused')).toBeVisible();
    await expect(first.page.getByRole('heading', { name: 'The share has ended' })).toHaveCount(0);
    await expect(second.page.getByRole('heading', { name: 'The share has ended' })).toHaveCount(0);

    const late = await joinViewer(browser, invite, 'Late Viewer');
    await approveViewer(page, 'Late Viewer');
    await expect(late.page.locator('.viewer-sharing-paused')).toBeVisible();
    await expect(page.getByText('3 active', { exact: true })).toBeVisible();

    await page.getByRole('button', { name: 'Resume sharing' }).click();
    await expect(page.getByText("You're sharing your screen", { exact: true })).toBeVisible();
    await expectViewerResolution(first.page, 2560, 1440);
    await expectViewerResolution(second.page, 2560, 1440);
    await expectViewerResolution(late.page, 2560, 1440);
    await expect(late.page.locator('.viewer-sharing-paused')).toHaveCount(0);

    const graceCard = page.locator('.peer-card').filter({ hasText: 'Grace Viewer' });
    await graceCard.getByRole('button', { name: 'Remove viewer' }).click();
    await expect(second.page.getByRole('heading', { name: 'You were removed' })).toBeVisible();
    await expectViewerLive(first.page);

    await page.getByRole('button', { name: 'Close room', exact: true }).click();
    await page.getByRole('button', { name: 'Close room now' }).click();
    await expect(first.page.getByRole('heading', { name: 'The share has ended' })).toBeVisible();
    await expect(late.page.getByRole('heading', { name: 'The share has ended' })).toBeVisible();

    await first.context.close();
    await second.context.close();
    await late.context.close();
  });

  test('relays chat between peers over the data channel while the room is idle', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await page.getByRole('button', { name: 'Open room' }).click();
    await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();

    const invite = await viewerInvite(page, baseURL ?? 'http://127.0.0.1:5173');
    const first = await joinViewer(browser, invite, 'First Viewer', false);
    const second = await joinViewer(browser, invite, 'Second Viewer', false);
    await expect(first.page.getByText('Nobody is sharing right now. Chat stays open.')).toBeVisible({ timeout: 15_000 });
    await expect(second.page.getByText('Nobody is sharing right now. Chat stays open.')).toBeVisible({ timeout: 15_000 });

    await page.getByPlaceholder('Message the room').fill('hello from the presenter');
    await page.getByPlaceholder('Message the room').press('Enter');
    await expect(first.page.getByText('hello from the presenter')).toBeVisible({ timeout: 15_000 });
    await expect(second.page.getByText('hello from the presenter')).toBeVisible();

    await first.page.getByPlaceholder('Message the room').fill('hi from a viewer');
    await first.page.getByPlaceholder('Message the room').press('Enter');
    await expect(page.getByText('hi from a viewer')).toBeVisible({ timeout: 15_000 });
    await expect(second.page.getByText('hi from a viewer')).toBeVisible({ timeout: 15_000 });

    await first.context.close();
    await second.context.close();
  });

  test('keeps the invitation secret out of HTTP-visible URL components and blocks a fifth approval', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await selectApprovalRequired(page);
    await page.getByRole('button', { name: 'Open room' }).click();
    await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
    const invite = await viewerInvite(page, baseURL ?? 'http://127.0.0.1:5173');
    const parsedInvite = new URL(invite);
    expect(parsedInvite.search).toBe('');
    expect(parsedInvite.hash.length).toBeGreaterThan(20);

    const viewers: ViewerHarness[] = [];
    for (const name of ['One', 'Two', 'Three', 'Four']) {
      const viewer = await joinViewer(browser, invite, `Viewer ${name}`);
      viewers.push(viewer);
      await approveViewer(page, `Viewer ${name}`);
      await expect(viewer.page.getByText('Negotiating secure media…', { exact: true })).toBeVisible();
    }
    const fifth = await joinViewer(browser, invite, 'Viewer Five');
    viewers.push(fifth);
    const pendingPrompt = page.locator('.join-prompt').filter({ hasText: 'Viewer Five' });
    await expect(pendingPrompt.getByRole('button', { name: 'Approve' })).toBeDisabled();
    await openRoomTab(page);
    await expect(page.getByText('4 of 4 slots used', { exact: true })).toBeVisible();

    for (const viewer of viewers) await viewer.context.close();
  });
});

async function enableSyntheticCapture(page: Page): Promise<void> {
  await page.addInitScript(() => {
    window.sessionStorage.setItem('clarity:test:synthetic-capture', 'enabled');
  });
}

async function openRoomTab(page: Page): Promise<void> {
  await page.getByRole('tab', { name: 'Room', exact: true }).click();
}

async function viewerInvite(presenter: Page, baseURL: string): Promise<string> {
  const roomId = new URL(presenter.url()).pathname.split('/').at(-1);
  if (!roomId) throw new Error('Presenter room id is missing.');
  const invite = await presenter.evaluate((id) =>
    window.sessionStorage.getItem(`clarity:room:${id}:viewer-url`), roomId);
  if (!invite) throw new Error('Viewer invitation is missing.');
  const parsed = new URL(invite);
  const testOrigin = new URL(baseURL);
  parsed.protocol = testOrigin.protocol;
  parsed.host = testOrigin.host;
  return parsed.toString();
}

async function joinViewer(
  browser: Browser,
  invite: string,
  name: string,
  requiresApproval = true,
): Promise<ViewerHarness> {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(invite);
  await expect(page).not.toHaveURL(/#/u);
  if (requiresApproval) {
    await page.getByLabel('Display name optional').fill(name);
    await page.getByRole('button', { name: 'Join room' }).click();
    await expect(page.getByRole('heading', { name: 'Waiting for the presenter' })).toBeVisible();
  } else {
    await expect(page.getByLabel('Display name optional')).toHaveCount(0);
  }
  return { context, page, name };
}

async function selectApprovalRequired(page: Page): Promise<void> {
  await page.getByRole('button', { name: /Ask me first/u }).click();
  await expect(page.getByRole('button', { name: /Ask me first/u })).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByRole('spinbutton', { name: /Viewer limit/u })).toHaveValue('4');
  await expect(page.getByRole('spinbutton', { name: /Viewer limit/u })).toBeEnabled();
}

async function approveViewer(presenter: Page, name: string): Promise<void> {
  const prompt = presenter.locator('.join-prompt').filter({ hasText: name });
  await expect(prompt).toBeVisible();
  await prompt.getByRole('button', { name: 'Approve' }).click();
}

async function expectViewerLive(page: Page): Promise<void> {
  await expect.poll(async () => page.locator('video').evaluate((video) => {
    const element = video as HTMLVideoElement;
    return element.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && element.videoWidth > 0;
  })).toBe(true);
}

async function expectViewerResolution(page: Page, width: number, height: number): Promise<void> {
  await expect.poll(async () => page.locator('video').evaluate((video) => {
    const element = video as HTMLVideoElement;
    return [element.videoWidth, element.videoHeight];
  })).toEqual([width, height]);
}

function metricValue(card: Locator, label: string): Locator {
  return card.locator('.metric-grid > div').filter({ hasText: label }).locator('dd');
}
