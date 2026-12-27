import { expect, test, type Browser, type BrowserContext, type Locator, type Page } from '@playwright/test';
import { settingsRow, start } from './groups-helper';

import {
  askToJoin, choose, closeRoom, enableSyntheticCapture, expectSharing, expectWatching, joinRequests, letIn,
  openRoom, openTab, roomState, shareScreen, stageMessage, statValue, viewerInvite,
} from './rooms';

interface ViewerHarness {
  context: BrowserContext;
  page: Page;
  name: string;
}

test.describe('Clarity Share browser mesh', () => {
  test('guest setup puts access, profile and Create room above the fold', async ({ page }) => {
    await page.goto('/welcome');
    for (const [width, height] of [[1280, 720], [390, 844], [320, 760]] as const) {
      await page.setViewportSize({ width, height });
      await expect(page.getByRole('group', { name: 'Who can join' })).toBeInViewport({ ratio: 1 });
      await expect(page.getByRole('radiogroup', { name: 'Best for' })).toBeInViewport({ ratio: 1 });
      await expect(page.getByRole('button', { name: 'Create room' })).toBeInViewport({ ratio: 1 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    }
  });

  test('identity replacement is isolated in Settings and defaults to Cancel', async ({ page }) => {
    await start(page, 'Casey');
    await page.goto('/friends');
    const code = page.locator('.friends-code');
    await expect(code).toHaveText(/^clr-/u);
    const original = await code.innerText();
    await expect(page.getByRole('button', { name: /Rotate|Replace identity/u })).toHaveCount(0);
    await page.getByRole('group', { name: 'You' }).getByRole('button', { name: 'Settings' }).click();
    const review = settingsRow(page, 'Replace your identity').getByRole('button', { name: 'Replace identity', exact: true });
    await review.click();
    const dialog = page.getByRole('dialog', { name: /Replace your identity/u });
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await page.keyboard.press('Control+k');
    await page.keyboard.press('Enter');
    await expect(dialog).not.toBeVisible();
    await expect(page.getByText(original, { exact: false }).last()).toBeVisible();
    await review.click();
    await page.keyboard.press('Escape');
    await expect(review).toBeFocused();
    await review.click();
    await dialog.getByRole('button', { name: 'Replace identity', exact: true }).click();
    await expect(page.getByText(/Identity replaced/u)).toBeVisible();
    await expect(page.getByLabel('Display name')).toHaveValue('Casey');
    await page.goto('/friends');
    await expect(code).toHaveText(/^clr-/u);
    await expect(code).not.toHaveText(original);
  });

  test('admits a selected friend after mutual contact confirmation', async ({ browser, page, baseURL }) => {
    const friend = await browser.newPage({ baseURL });
    try {
      await enableSyntheticCapture(page);
      for (const client of [page, friend]) {
        await client.goto('/');
        const host = new URL(client.url()).host;
        await expect(client.getByText('Room chat disappears when the room ends. Group messages and DMs are saved on this server, ' + host + '.')).toBeVisible();
        await client.getByLabel('Your name').fill(client === friend ? 'Viewer' : 'Host');
        await client.getByRole('button', { name: 'Continue' }).click();
        await client.getByRole('button', { name: 'Go to Home' }).click();
        await expect(client.getByRole('main').getByRole('button', { name: 'Add a friend' })).toBeVisible();
        await client.goto('/friends');
      }
      const code = friend.locator('.friends-code');
      await expect(code).toHaveText(/^clr-/iu);
      await page.getByLabel('Friend code', { exact: true }).fill(await code.innerText());
      await page.getByLabel('Nickname').fill('Test contact');
      await page.getByRole('button', { name: 'Send request' }).click();
      await friend.getByRole('button', { name: /^Accept / }).click();
      await expect(page.getByLabel('Your friends').getByText('Test contact')).toBeVisible();
      await page.goto('/welcome');
      await page.getByRole('radio', { name: 'Friends only' }).check();
      await page.getByRole('checkbox', { name: /Test contact/u }).check();
      await page.getByRole('button', { name: 'Create room' }).click();
      await shareScreen(page);
      await friend.goto(await viewerInvite(page, baseURL));
      await friend.getByRole('button', { name: 'Join room' }).click();
      await expectWatching(friend);
      await expect(joinRequests(page)).toHaveCount(0);
      // The host's own name for a friend counts, not the one the friend gives.
      await expect((await openTab(page, 'People')).getByText('Test contact')).toBeVisible();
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
    await start(page, 'Casey');
    const nav = page.getByRole('navigation', { name: 'Tabs' });
    const back = page.getByRole('button', { name: 'Back', exact: true });
    for (const name of ['Friends', 'Settings', 'Home']) {
      const link = nav.getByRole('link', { name });
      await link.click();
      await expect(link).toHaveAttribute('aria-current', 'page');
      if (name === 'Settings') {
        await page.getByRole('link', { name: 'Server and network', exact: true }).click();
        const server = settingsRow(page, 'Server address');
        await expect(server.locator('code')).toHaveText(new URL(page.url()).origin);
        await expect(server.getByRole('textbox')).toHaveCount(0);
        await back.click();
        await page.getByRole('link', { name: 'Screen sharing', exact: true }).click();
        await page.getByLabel('Preferred codec').selectOption('VP8');
        await page.getByRole('switch', { name: 'Adapt to slow connections' }).setChecked(false);
        await back.click();
      }
    }
    const create = page.getByRole('main').getByRole('button', { name: 'Create a room' });
    await create.click();
    const modal = page.getByRole('dialog', { name: 'Create a room' });
    await expect(modal).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(create).toBeFocused();
    await create.click();
    await expect(modal.getByRole('button', { name: 'Create room' })).toBeInViewport({ ratio: 1 });
    await modal.getByRole('button', { name: 'Create room' }).click();
    // What was chosen in Settings holds here. The codec is a technical detail, so it is in Stats.
    const codec = page.getByLabel('Preferred codec');
    await expect(codec).toHaveCount(0);
    await page.getByRole('button', { name: 'Quality' }).click();
    await expect(page.getByRole('switch', { name: 'Adapt to slow connections' })).not.toBeChecked();
    await page.keyboard.press('Escape');
    await shareScreen(page);
    await expect(page.getByRole('button', { name: 'Stop sharing' })).toBeVisible();
    const copy = page.getByRole('button', { name: 'Copy invite link' });
    await copy.click();
    const field = page.getByLabel('Text to copy');
    await expect(field).toHaveValue(/\/r\/.+#.+/u);
    await expect(field).toBeFocused();
    expect(await field.evaluate((node: HTMLInputElement) =>
      node.selectionStart === 0 && node.selectionEnd === node.value.length)).toBe(true);
    await page.keyboard.press('Escape');
    await expect(field).toHaveCount(0);
    await expect(copy).toBeFocused();
    const chat = page.getByRole('tab', { name: 'Chat' });
    await chat.focus();
    await page.keyboard.press('ArrowRight');
    await expect(page.getByRole('tab', { name: 'People' })).toBeFocused();
    await page.keyboard.press('End');
    await expect(page.getByRole('tab', { name: 'Stats' })).toHaveAttribute('aria-selected', 'true');
    await expect(codec).toHaveValue('VP8');
    for (const width of [320, 390, 768, 1024, 1200]) {
      await page.setViewportSize({ width, height: 760 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await expectTidyBar(page.getByRole('group', { name: 'Sharing controls' }));
      await expect(page.getByRole('button', { name: 'Stop sharing' })).toBeInViewport({ ratio: 1 });
      await page.getByRole('button', { name: 'More', exact: true }).click();
      await expect(page.getByRole('menuitem', { name: 'Close room' })).toBeInViewport({ ratio: 1 });
      await page.keyboard.press('Escape');
    }
    await closeRoom(page);
  });

  test('closes one layer with each Escape over theatre and gives focus back', async ({ page }) => {
    await enableSyntheticCapture(page);
    await openRoom(page);
    await shareScreen(page);
    const header = page.getByRole('banner');
    await page.getByRole('button', { name: 'Theatre' }).click();
    await expect(header).toHaveCount(0);
    const quality = page.getByRole('button', { name: 'Quality' });
    await quality.click();
    await expect(page.getByRole('dialog', { name: 'Quality' })).toBeVisible();
    const chat = page.getByRole('button', { name: 'Chat' });
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog', { name: 'Quality' })).toHaveCount(0);
    await expect(quality).toBeFocused();
    await expect(header).toHaveCount(0);
    await chat.click();
    const message = page.getByPlaceholder('Message the room');
    await expect(message).toBeFocused();
    await test.step('the search palette keeps room shortcuts and Escape inside its own layer', async () => {
      const palette = page.getByRole('dialog', { name: 'Search' });
      await page.keyboard.press('Control+k');
      await expect(palette.getByRole('combobox')).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(palette.getByRole('button', { name: 'Cancel' })).toBeFocused();
      await page.keyboard.press('t');
      await page.keyboard.press('Control+k');
      await expect(palette).toHaveCount(0);
      await expect(header).toHaveCount(0);
      await expect(message).toBeFocused();

      await page.keyboard.press('Control+k');
      await expect(palette.getByRole('combobox')).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(palette).toHaveCount(0);
      await expect(message).toBeFocused();
    });
    await page.keyboard.press('Escape');
    await expect(page.getByRole('log')).toHaveCount(0);
    await expect(chat).toBeFocused();
    await expect(header).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(header).toBeVisible();
    await expect(page.getByRole('button', { name: 'Theatre' })).toBeFocused();
    // Beside the picture the panel stays. Closing it there would take nothing out of the way.
    await page.keyboard.press('Escape');
    await expect(page.getByRole('log')).toBeVisible();
  });

  test('keeps joining and theatre controls accessible on short and narrow screens', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await openRoom(page, { askFirst: true });
    const viewer = await browser.newPage({ hasTouch: true, viewport: { width: 568, height: 260 } });
    try {
      await viewer.goto(await viewerInvite(page, baseURL));
      const join = viewer.getByRole('button', { name: 'Join room' });
      await expect(join).toBeInViewport({ ratio: 1 });
      await expect(join).toHaveAccessibleDescription(/network address/u);
      await expect(viewer.getByText(/network address/u)).toBeInViewport({ ratio: 1 });
      const name = 'Nora, from the design team';
      await page.setViewportSize({ width: 320, height: 560 });
      await askToJoin(viewer, name);
      const who = joinRequests(page).getByText(name, { exact: true });
      await expect(who).toBeInViewport({ ratio: 1 });
      expect(await who.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
      await letIn(page, name);
      await shareScreen(page);
      await expectWatching(viewer);

      await page.setViewportSize({ width: 390, height: 640 });
      await page.getByRole('button', { name: 'Theatre' }).click();
      // In a narrow theatre, Chat used to cover Quality.
      await page.getByRole('button', { name: 'Quality' }).click();
      await expect(page.getByRole('dialog', { name: 'Quality' })).toBeVisible();
      await page.keyboard.press('Escape');
      await page.getByRole('button', { name: 'Stop sharing' }).click({ trial: true });

      await viewer.setViewportSize({ width: 320, height: 560 });
      await viewer.getByRole('button', { name: 'Theatre' }).tap();
      const pointer = viewer.getByRole('button', { name: 'Pointer' });
      await pointer.tap();
      await expect(pointer).toHaveAttribute('aria-pressed', 'true');
      await viewer.getByRole('button', { name: 'Chat' }).tap();
      await expect(viewer.getByPlaceholder('Message the room')).toBeInViewport({ ratio: 1 });
      // The panel stays out of the way of both rows of touch controls.
      await pointer.tap();
      await expect(pointer).toHaveAttribute('aria-pressed', 'false');
      await viewer.getByRole('button', { name: 'Leave room' }).tap();
      await expect(viewer.getByRole('group', { name: 'Viewing controls' })).toHaveCount(0);
    } finally {
      await viewer.close();
    }
  });

  test('defaults to public admission and connects an invited viewer without approval', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await expect(page.getByRole('radio', { name: 'Anyone' })).toBeChecked();
    // Nobody has to be let in, so the limit is always the largest. Access says it below.
    await expect(page.getByLabel('Viewer limit')).toHaveCount(0);
    await page.getByRole('button', { name: 'Create room' }).click();
    await expect(roomState(page)).toHaveText('Not sharing');
    const header = page.getByRole('banner');
    await expect(header.getByText('Only you here')).toBeVisible();
    await expect(header.getByText(/^\d+h \d+m left$/u)).toBeVisible();
    await expect(page.getByRole('main').getByText('Anyone with the link can watch.')).toBeVisible();
    await shareScreen(page);

    const bar = page.getByRole('group', { name: 'Sharing controls' });
    await expectTidyBar(bar);
    await expect(bar.getByRole('button', { name: 'Change source' })).toBeInViewport({ ratio: 1 });
    // Settings stay out of the way until they are asked for.
    await expect(page.getByRole('switch', { name: 'Share sound' })).toHaveCount(0);
    const missing = 'Shared without sound. Change the source, and turn on sound in the browser as well.';
    const note = page.getByRole('main').getByRole('status').filter({ hasText: missing });
    await expect(note).toBeInViewport({ ratio: 1 });
    await page.getByRole('main').getByRole('button', { name: 'Dismiss' }).click();
    await expect(note).toHaveCount(0);
    await bar.getByRole('button', { name: 'Sound' }).click();
    await expect(page.getByRole('switch', { name: 'Share sound' })).toBeChecked();
    await expect(page.getByRole('dialog', { name: 'Sound' }).getByText(missing)).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('radiogroup', { name: 'Largest size' })).toHaveCount(0);
    await bar.getByRole('button', { name: 'Quality' }).click();
    await expect(page.getByRole('radiogroup', { name: 'Largest size' })).toBeVisible();
    await expect(page.getByRole('switch', { name: 'Adapt to slow connections' })).toBeChecked();
    await page.keyboard.press('Escape');

    const invite = await viewerInvite(page, baseURL);
    const viewer = await joinViewer(browser, invite, 'Public Viewer', false);
    await expectWatching(viewer.page);
    await expect(roomState(page)).toContainText('Guest is watching');
    await expect(header.getByText('2 here')).toBeVisible();
    await expect(page.getByRole('main').getByRole('status').filter({ hasText: '2 here' })).toHaveCount(1);
    await expect(joinRequests(page)).toHaveCount(0);
    const picture = viewer.page.getByRole('group', { name: 'Shared screen' });
    const video = picture.locator('video');
    await picture.press('Enter');
    await expect(picture).toHaveAttribute('data-mode', 'actual');
    await picture.press('Space');
    await expect(picture).toHaveAttribute('data-mode', 'fit');
    await video.click();
    await expect(picture).toHaveAttribute('data-mode', 'actual');
    await viewer.page.getByRole('button', { name: 'Chat' }).focus();
    await viewer.page.keyboard.press('f');
    await expect(picture).toHaveAttribute('data-mode', 'fit');
    await video.click({ modifiers: ['Shift'] });
    await expect(page.locator('.stage-pointer')).toBeVisible();
    await expect(viewer.page.locator('.stage-pointer')).toBeVisible();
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
    await expect(page.locator('.presenter-preview polyline')).toHaveCount(1);
    await expect(picture.locator('polyline')).toHaveCount(1);
    const pointers = page.getByRole('button', { name: 'Pointers' });
    await expect(pointers).toHaveAttribute('aria-pressed', 'true');
    await pointers.click();
    await expect(pointers).toHaveAttribute('aria-pressed', 'false');
    await expect(page.locator('.stage-pointer')).toHaveCount(0);
    await video.click({ modifiers: ['Shift'] });
    await expect(viewer.page.locator('.stage-pointer')).toHaveCount(0);
    await expect(page.locator('.stage-pointer')).toHaveCount(0);

    await choose(page, 'Access');
    await expect(page.getByLabel('Viewer limit')).toHaveValue('10');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: 'More', exact: true })).toBeFocused();
    const access = header.getByRole('button', { name: 'Access: Anyone with the link' });
    await access.click();
    await expect(page.getByRole('dialog', { name: 'Access' })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(access).toBeFocused();
    const people = await openTab(page, 'People');
    await expect(people.getByText('Anyone with the link can watch. 1 of 10 places taken.')).toBeVisible();
    const row = people.locator('.ui-nav-row').nth(1);
    await expect(row).toContainText('Guest');
    await expect(row).toContainText('Good connection');
    await (await openTab(viewer.page, 'People')).getByRole('button', { name: 'Add your name' }).click();
    await viewer.page.getByLabel('Your name').fill('Public Viewer');
    await viewer.page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(viewer.page.getByRole('button', { name: 'Change name' })).toBeFocused();
    await expect(row).toContainText('Public Viewer');
    // Everything technical is in Stats, and only there.
    await expect(page.locator('.stat-rows')).toHaveCount(0);
    const details = (await openTab(page, 'Stats')).getByRole('group').filter({ hasText: 'Public Viewer' });
    await expect(statValue(details, 'Video codec')).toHaveText('AV1', { timeout: 10_000 });
    await expect(statValue(details, 'Quality level')).toHaveText('Text, high');
    const saving = (await openTab(viewer.page, 'Stats')).getByRole('switch', { name: 'Save bandwidth' });
    await saving.check();
    await expect(statValue(details, 'Quality level')).toHaveText('Text, low', { timeout: 10_000 });
    await expect(details.getByText('They turned on Save bandwidth.')).toBeVisible();
    await saving.uncheck();
    await expect(statValue(details, 'Quality level')).toHaveText('Text, high', { timeout: 10_000 });
    await expect(page.getByRole('img', { name: /Upload bitrate over the last 30 seconds/u })).toBeVisible();
    await expect(page.locator('.bitrate-graph polyline')).toBeVisible();
    const download = page.waitForEvent('download');
    await page.getByRole('button', { name: 'Export report' }).click();
    const saved = await download;
    expect(saved.suggestedFilename()).toBe('clarity-diagnostics.json');
    const report = await saved.createReadStream();
    let json = '';
    for await (const part of report) json += String(part);
    expect(JSON.parse(json)).toBeTruthy();
    expect(json).not.toContain('Public Viewer');
    expect(json).not.toContain(new URL(invite).hash.slice(1));
    expect(json).not.toContain(new URL(invite).pathname.split('/').at(-1));
    await viewer.page.getByRole('button', { name: 'Leave room' }).click();
    await expect(header.getByText('Only you here')).toBeVisible();
    await viewer.context.close();
  });

  test('approves independent viewers, pauses and resumes sharing, removes one, and ends cleanly', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await selectApprovalRequired(page);
    await page.getByRole('button', { name: 'Create room' }).click();
    await expect(page).toHaveURL(/\/present\//u);
    await expect(roomState(page)).toHaveText('Not sharing');
    await shareScreen(page);
    const here = page.getByRole('banner');

    const invite = await viewerInvite(page, baseURL);
    const first = await joinViewer(browser, invite, 'Ada Viewer');
    await letIn(page, 'Ada Viewer');
    await expectWatching(first.page);
    await expect(first.page).not.toHaveURL(/#/u);

    const controls = first.page.getByRole('group', { name: 'Viewing controls' });
    const picture = first.page.getByRole('group', { name: 'Shared screen' });
    await expectTidyBar(controls);
    await controls.getByRole('button', { name: 'Picture size: Fit' }).click();
    const sizes = first.page.getByRole('dialog', { name: 'Picture size' });
    await sizes.getByRole('radio', { name: 'Fill' }).check();
    await expect(picture).toHaveAttribute('data-mode', 'fill');
    await sizes.getByRole('radio', { name: 'Actual size' }).check();
    await expect(picture).toHaveAttribute('data-mode', 'actual');
    await sizes.getByRole('slider', { name: 'Zoom' }).press('ArrowRight');
    await expect(controls.getByRole('button', { name: 'Picture size: 125%' })).toBeVisible();
    await expect(picture.locator('video')).toHaveCSS('width', '3200px');
    await sizes.getByRole('radio', { name: 'Fit' }).check();
    await expect(picture).toHaveAttribute('data-mode', 'fit');
    await first.page.keyboard.press('Escape');
    await openTab(first.page, 'Stats');
    await expect(first.page.locator('.stat-rows')).toBeVisible();
    const full = first.page.getByRole('button', { name: 'Full screen' });
    await expect(full).toBeVisible();
    if (await first.page.evaluate(() => document.fullscreenEnabled)) {
      await full.click();
      const fullscreen = first.page.locator('.room:fullscreen');
      await expect(fullscreen).toBeVisible();
      await expect(full).toHaveAccessibleName('Leave full screen');
      const toggle = fullscreen.getByRole('button', { name: 'Chat' });
      await toggle.click();
      await expect(fullscreen.getByRole('log')).toBeInViewport();
      await toggle.click();
      await expect(fullscreen.getByRole('log')).toHaveCount(0);
      await full.click();
      await expect(fullscreen).toHaveCount(0);
    }

    const second = await joinViewer(browser, invite, 'Grace Viewer');
    await letIn(page, 'Grace Viewer');
    await expectWatching(second.page);
    await expectWatching(first.page);

    await page.getByRole('button', { name: 'Change source' }).click();
    await expectSharing(page);
    await expectWatching(first.page);
    await expectWatching(second.page);

    const floats = await first.page.evaluate(() => document.pictureInPictureEnabled);
    const floating = () => expect.poll(() => first.page.evaluate(() => document.pictureInPictureElement !== null));
    if (floats) {
      await first.page.getByRole('button', { name: 'Open in a window' }).click();
      await floating().toBe(true);
    }
    await page.getByRole('button', { name: 'Pause', exact: true }).click();
    await expect(roomState(page)).toHaveText('Paused');
    await expect(here.getByText('3 here')).toBeVisible();
    // Its own window stays, with a few words in the shape of the picture.
    if (floats) await expectViewerResolution(first.page, 960, 540);
    for (const viewer of [first, second]) {
      await expect(stageMessage(viewer.page, 'Sharing is paused')).toBeVisible();
      await expect(roomState(viewer.page)).toHaveText('');
      await expect(stageMessage(viewer.page, 'This room has ended')).toHaveCount(0);
    }

    const late = await joinViewer(browser, invite, 'Late Viewer');
    await letIn(page, 'Late Viewer');
    await expect(stageMessage(late.page, 'Sharing is paused')).toBeVisible();
    await expect(here.getByText('4 here')).toBeVisible();

    await page.getByRole('button', { name: 'Resume sharing' }).click();
    await expectSharing(page);
    await expectViewerResolution(first.page, 2560, 1440);
    await expectViewerResolution(second.page, 2560, 1440);
    await expectViewerResolution(late.page, 2560, 1440);
    await expect(stageMessage(late.page, 'Sharing is paused')).toHaveCount(0);
    if (floats) {
      await floating().toBe(true);
      await first.page.getByRole('button', { name: 'Bring back' }).click();
      await floating().toBe(false);
      await expectWatching(first.page);
    }

    const people = await openTab(page, 'People');
    await people.getByText('Grace Viewer').hover();
    await people.getByRole('button', { name: 'Options for Grace Viewer' }).click();
    await page.getByRole('menuitem', { name: 'Remove' }).click();
    const question = page.getByRole('dialog', { name: 'Remove Grace Viewer?' });
    await expect(question.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await question.getByRole('button', { name: 'Remove' }).click();
    await expect(stageMessage(second.page, 'You were removed')).toBeVisible();
    await expectWatching(first.page);

    await closeRoom(page);
    for (const viewer of [first, late]) {
      await expect(stageMessage(viewer.page, 'This room has ended')).toBeVisible();
      await expect(viewer.page.locator('video')).toHaveCount(0);
    }

    await first.context.close();
    await second.context.close();
    await late.context.close();
  });

  test('leads back into a room that was left, from any tab, or closes it from there', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await openRoom(page);
    await shareScreen(page);
    const viewer = await browser.newPage();
    await viewer.goto(await viewerInvite(page, baseURL));
    await expectWatching(viewer);
    const wayBack = (tab: Page) => tab.getByRole('region', { name: 'Happening now' });

    await choose(page, 'Leave room');
    await page.getByRole('dialog', { name: 'Leave your room?' }).getByRole('button', { name: 'Leave room' }).click();
    await expect(wayBack(page)).toContainText(/Your room is still open.*It closes in \d+ seconds without you\./u);
    await page.reload();
    const other = await page.context().newPage();
    await other.goto('/');
    await expect(wayBack(page)).toBeVisible();
    await wayBack(other).getByRole('link', { name: 'Go back to your room' }).click();
    await expect(roomState(other)).toHaveText('Not sharing');
    await expect(wayBack(page)).toHaveCount(0);

    // A tab that is closed leaves the room as well.
    await other.close();
    await wayBack(page).getByRole('button', { name: 'Close room' }).click();
    await expect(wayBack(page)).toHaveCount(0);
    await expect(stageMessage(viewer, 'This room has ended')).toBeVisible();
    await viewer.close();
  });

  test('has a room in one tab at a time, and leads back to it once that one is gone', async ({ page }) => {
    await enableSyntheticCapture(page);
    await openRoom(page);
    await shareScreen(page);
    const other = await page.context().newPage();
    await other.goto(page.url());
    await expect(roomState(other)).toHaveText('Not sharing');
    await expect(stageMessage(page, 'Your room moved to another tab')).toBeVisible();
    await page.getByRole('button', { name: 'Use this tab' }).click();
    await expect(roomState(page)).toHaveText('Not sharing');
    await expect(stageMessage(other, 'Your room moved to another tab')).toBeVisible();

    // The tab without the room goes away, and nothing is left to come back to.
    const wayBack = other.getByRole('region', { name: 'Happening now' });
    await other.goto('/welcome');
    await expect(other.getByRole('button', { name: 'Create room' })).toBeVisible();
    await expect(wayBack).toHaveCount(0);
    await page.close();
    await expect(wayBack).toContainText('Your room is still open');
    await wayBack.getByRole('button', { name: 'Close room' }).click();
    await expect(wayBack).toHaveCount(0);
  });

  test('relays chat between peers over the data channel while the room is idle', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await openRoom(page);

    const invite = await viewerInvite(page, baseURL);
    const first = await joinViewer(browser, invite, 'First Viewer', false);
    const second = await joinViewer(browser, invite, 'Second Viewer', false);
    for (const viewer of [first, second]) {
      await expect(stageMessage(viewer.page, 'Waiting for the presenter to share')).toBeVisible({ timeout: 15_000 });
    }

    // On a middling window the chat lies over the stage, so it waits behind its button.
    await first.page.setViewportSize({ width: 1024, height: 700 });
    const toggle = first.page.getByRole('button', { name: 'Chat' });
    await expect(toggle).toHaveCount(1);
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(first.page.getByRole('log')).toHaveCount(0);
    await page.getByPlaceholder('Message the room').fill('hello from the presenter');
    await page.getByPlaceholder('Message the room').press('Enter');
    await expect(page.getByText('Everyone here sees this. Nothing is saved.')).toBeVisible();
    await expect(toggle).toContainText('1 unread', { timeout: 15_000 });
    await toggle.click();
    await expect(toggle).not.toContainText('unread');
    await expect(first.page.getByText('hello from the presenter')).toBeVisible();
    await expect(second.page.getByText('hello from the presenter')).toBeVisible();
    const composer = first.page.getByPlaceholder('Message the room');
    await composer.fill('unsent');
    await toggle.click();
    await expect(composer).toHaveCount(0);

    // A phone shows it under the stage from the start and can hide it to make more room.
    await first.page.setViewportSize({ width: 390, height: 844 });
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    await toggle.click();
    await expect(composer).toHaveCount(0);
    await toggle.click();
    await expect(composer).toBeInViewport({ ratio: 1 });
    await expect(composer).toHaveValue('unsent');
    await first.page.setViewportSize({ width: 390, height: 440 });
    await expect(composer).toBeInViewport({ ratio: 1 });
    expect((await first.page.locator('.room-stage').boundingBox())!.height).toBeGreaterThan(90);

    // The draft goes along into theatre and back.
    await first.page.setViewportSize({ width: 1024, height: 700 });
    await shareScreen(page);
    await expectWatching(first.page);
    await first.page.getByRole('button', { name: 'Theatre' }).click();
    await expect(composer).toHaveCount(0);
    await toggle.click();
    await expect(composer).toHaveValue('unsent');
    const move = first.page.getByRole('button', { name: 'Move panel' });
    await move.press('ArrowDown');
    await expect(first.page.getByRole('menuitem', { name: 'Top left' })).toBeFocused();
    await first.page.keyboard.press('Enter');
    await expect(move).toBeFocused();
    const card = first.page.getByRole('complementary', { name: 'Room panel' });
    await expect.poll(async () => (await card.boundingBox())!.x).toBeLessThan(16);
    await expect.poll(async () => (await card.boundingBox())!.y).toBeLessThan(16);
    await expect(composer).toHaveValue('unsent');
    await first.page.getByRole('button', { name: 'Close panel' }).click();
    await first.page.getByRole('button', { name: 'Theatre' }).click();
    await toggle.click();
    await expect(composer).toHaveValue('unsent');

    await composer.fill('hi from a viewer');
    await composer.press('Enter');
    await expect(page.getByText('hi from a viewer')).toBeVisible({ timeout: 15_000 });
    await expect(second.page.getByText('hi from a viewer')).toBeVisible({ timeout: 15_000 });

    await first.context.close();
    await second.context.close();
  });

  test('keeps the invitation secret out of HTTP-visible URL components and blocks a fifth approval', async ({ browser, page, baseURL }) => {
    await enableSyntheticCapture(page);
    await page.goto('/welcome');
    await selectApprovalRequired(page);
    await page.getByRole('button', { name: 'Create room' }).click();
    await expect(roomState(page)).toHaveText('Not sharing');
    const invite = await viewerInvite(page, baseURL);
    const parsedInvite = new URL(invite);
    expect(parsedInvite.search).toBe('');
    expect(parsedInvite.hash.length).toBeGreaterThan(20);

    const viewers: ViewerHarness[] = [];
    for (const name of ['One', 'Two', 'Three', 'Four']) {
      const viewer = await joinViewer(browser, invite, `Viewer ${name}`);
      viewers.push(viewer);
      await letIn(page, `Viewer ${name}`);
      await expect(stageMessage(viewer.page, 'Waiting for the presenter to share')).toBeVisible();
    }
    const fifth = await joinViewer(browser, invite, 'Viewer Five');
    viewers.push(fifth);
    const requests = joinRequests(page);
    await expect(requests.getByRole('button', { name: 'Let in Viewer Five' })).toBeDisabled();
    await expect((await openTab(page, 'People')).getByText(/4 of 4 places taken\.$/u)).toBeVisible();

    // The request says how to make room, and then there is room.
    await requests.getByRole('button', { name: 'Change limit' }).click();
    await page.getByLabel('Viewer limit').selectOption('5');
    await expect(page.getByText('4 of 5 places taken.', { exact: true })).toBeVisible();
    await page.keyboard.press('Escape');
    await letIn(page, 'Viewer Five');
    await expect(stageMessage(fifth.page, 'Waiting for the presenter to share')).toBeVisible();
    await expect(requests).toHaveCount(0);

    for (const viewer of viewers) await viewer.context.close();
  });
});

/** Every control is all there, in one row, and none covers another. */
async function expectTidyBar(bar: Locator): Promise<void> {
  await expect.poll(() => bar.evaluate((node) => {
    const box = node.getBoundingClientRect();
    let end = box.left;
    const buttons = [...node.querySelectorAll('button')];
    const misplaced = buttons.filter((button) => {
      const at = button.getBoundingClientRect();
      const fits = at.left >= end - 0.5 && at.top >= box.top - 0.5 &&
        at.bottom <= box.bottom + 0.5 && at.right <= box.right + 0.5;
      end = at.right;
      return !fits;
    });
    return { some: buttons.length > 2, misplaced: misplaced.map((button) => button.ariaLabel ?? button.textContent) };
  })).toEqual({ some: true, misplaced: [] });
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
    await askToJoin(page, name);
    await expect(stageMessage(page, 'Waiting to be let in')).toBeVisible();
  } else {
    await expect(page.getByLabel('Your name')).toHaveCount(0);
  }
  return { context, page, name };
}

async function selectApprovalRequired(page: Page): Promise<void> {
  await page.getByRole('radio', { name: 'Ask me first' }).check();
  await expect(page.getByRole('radio', { name: 'Ask me first' })).toBeChecked();
  await expect(page.getByLabel('Viewer limit')).toHaveValue('4');
  await expect(page.getByLabel('Viewer limit')).toBeEnabled();
}

async function expectViewerResolution(page: Page, width: number, height: number): Promise<void> {
  await expect.poll(async () => page.locator('video').evaluate((video) => {
    const element = video as HTMLVideoElement;
    return [element.videoWidth, element.videoHeight];
  })).toEqual([width, height]);
}
