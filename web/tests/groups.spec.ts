import { sustainCall } from './voice-soak';
import { advancingMics, checkTextSwitch, exerciseLink, glyphFidelity, identifyMics, mutedShareBytes, verifyLocalMute, verifyMediaPath, viewerLink } from './voice-link';
import { withPickerApps } from './voice-picker';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { createServer, request as httpRequest } from 'node:http';
import { connect } from 'node:net';
import { resolve } from 'node:path';
import {
  dropSignaling, liveMics, mediaPaths, observeSignaling, observeVoice, packetShaper, receivedEnergy, receivedLoss,
  recoveryCounts, replaceRoutes, screenUpload, sendingCopies, voicePath, withoutPeerTicket,
} from './voice-helper';
import {
  addChannel, arriving, askToBan, audioSettings, ban, callPanel, callView, changeShare, channelRow, chooseQuality, closeDialog, closePopups, codeOf, comeBack, composer, confirm, conversationMenu,
  createGroup, deafen, directRows,
  goHome, goneGroup, groupMenu, groupSettings, groupTile, inCall, invitationLink, invitationReview, invite, joinCall, joinGroup, leaveCall, mention, messageMenu, messages, messageTools, messageWith,
  mic, micIn, muted, open, openAddGroup, openCreator, others, pauseShare, people, pushToTalk, react, reactions, resumeShare, say, screenFrom, screenStats, screenTool, screenVolume, sendButton, share,
  showCall, showDeviceCode, showGroup, sidebar, soundOf, start, stopShare, tabs, unmute, useDeviceCode, watchButtons, watchedScreen, watchNewShare,
} from './groups-helper';
import { startGifService } from './gif-service';
import { chromium, expect, test, type Locator, type Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off' });

test('a keyboard can skip the sidebar and return from search without losing its place', async ({ page }) => {
  await openCreator(page);
  await page.goto('/settings/privacy');
  const skip = page.getByRole('button', { name: 'Skip to content' });
  await skip.focus();
  await expect(skip).toBeInViewport();
  await page.keyboard.press('Enter');
  const main = page.getByRole('main');
  await expect(main).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(main.locator(':focus')).toHaveCount(1);
  const search = page.getByRole('button', { name: 'Search', exact: true });
  await search.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('combobox', { name: 'Search' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(search).toBeFocused();
});

test('the smallest phone can get started without opening the keyboard or sharing a screen', async ({ browser, baseURL }) => {
  const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 320, height: 640 },
    userAgent: 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/125.0.0.0 Mobile Safari/537.36' });
  try {
    await phone.goto('/onboarding');
    const name = phone.getByLabel('Your name');
    await expect(name).toBeInViewport();
    await expect(name).not.toBeFocused();
    for (const entry of ['Continue as guest', 'Link this browser']) {
      const link = phone.getByRole('link', { name: entry });
      await expect(link).toBeInViewport();
      // The link's pseudo-element extends over the icon and caption.
      expect(await link.evaluate(element => {
        const row = element.closest('.ui-nav-row')!.getBoundingClientRect();
        const middle = row.y + row.height / 2;
        return [-21.5, 21.5].every(offset => element.contains(document.elementFromPoint(row.x + 20, middle + offset)));
      })).toBe(true);
    }
    await name.fill('Rowan');
    await phone.getByRole('button', { name: 'Continue', exact: true }).tap();
    const copy = phone.getByRole('button', { name: 'Copy friend code' });
    await expect(copy).toBeVisible();
    await phone.addStyleTag({ content: 'html { font-size: 200% !important; }' });
    expect(await copy.locator('.ui-button__label').evaluate(label => label.scrollWidth <= label.clientWidth)).toBe(true);
    await phone.getByRole('button', { name: 'Go to Home' }).tap();
    const navigation = tabs(phone);
    await expect(navigation).toBeInViewport();
    expect(await navigation.evaluate(bar => Array.from(bar.children).every(tab => {
      const bounds = tab.getBoundingClientRect();
      return Array.from(tab.children).every(child => {
        const rect = child.getBoundingClientRect();
        return rect.left >= bounds.left && rect.right <= bounds.right;
      });
    }))).toBe(true);
    await phone.addStyleTag({ content: 'html { font-size: 100% !important; }' });
    await expect(phone.getByRole('button', { name: 'Join with a link or code' })).toBeInViewport();
    await expect(phone.getByRole('button', { name: 'Create a room' })).toHaveCount(0);
    await expect(phone.getByRole('button', { name: 'Add a friend' })).toBeInViewport();
    expect(await phone.locator('main').evaluate(main => main.scrollWidth <= main.clientWidth)).toBe(true);
    await phone.getByRole('button', { name: 'Search', exact: true }).tap();
    await expect(phone.getByRole('option', { selected: true })).toHaveAccessibleName('Join with a link or code');
    await expect(phone.getByRole('option', { name: /Create a room/ })).toHaveCount(0);
    await phone.getByRole('combobox', { name: 'Search' }).fill('Create a room');
    await expect(phone.getByRole('option', { name: 'Create a room Requires a computer' })).toBeVisible();
  } finally {
    await phone.close();
  }
});

test('misplaced room links stay out of group commands and searched codes wait for review', async ({ page }) => {
  await openCreator(page);
  await openAddGroup(page);
  const field = page.getByLabel('Invitation link or code', { exact: true });
  await field.fill('https://example.test/r/room');
  await field.press('Enter');
  await expect(page.getByText('That isn’t a whole invitation. Copy all of it, and paste it here.')).toBeVisible();
  await field.fill('https://example.test/r/room#secret');
  await expect(page.getByText('This is a link to a room on example.test.')).toBeVisible();
  const code = randomUUID().replaceAll('-', '');
  await page.keyboard.press('Control+k');
  await page.getByRole('combobox', { name: 'Search' }).fill(code);
  await page.getByRole('option', { name: 'Review this invitation' }).click();
  // Nobody made this one, and looking at it is as far as it gets.
  await expect(invitationReview(page).getByRole('heading', { name: 'This invitation no longer works' })).toBeVisible();
  await expect(page).toHaveURL('/groups');
  await page.reload();
  // This test account may already have a group. On reload that group's
  // conversation then takes the place of the empty Add a group page.
  await expect(field.or(page.getByRole('region', { name: /^Messages in /u }))).toBeVisible();
  await expect(invitationReview(page)).toHaveCount(0);
  await openAddGroup(page);
  await expect(field).toHaveValue('');
});

test('search opens a channel, and Home and a room return to it', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await page.keyboard.press('Control+k');
  const search = page.getByRole('combobox', { name: 'Search' });
  await search.fill('no-such-' + name);
  await search.press('ArrowDown');
  await search.press('Enter');
  await expect(page.getByText('Nothing matches', { exact: true })).toBeVisible();
  await search.fill('');
  for (let n = 0; n < 12; n++) await search.press('ArrowDown');
  await expect(page.getByRole('option', { selected: true })).toBeInViewport();
  await page.keyboard.press('Escape');
  await goHome(page);
  await page.keyboard.press('Control+k');
  await search.fill('#general ' + name);
  await page.keyboard.press('Enter');
  const chat = messages(page);
  await expect(chat).toBeInViewport();
  await expect(page).toHaveURL('/groups');
  await goHome(page);
  await expect(chat).toHaveCount(0);
  await groupTile(page, name).click();
  await expect(chat).toBeInViewport();
  await expect(page).toHaveURL('/groups');
  for (const close of [true, false]) {
    await page.keyboard.press('Control+k');
    await page.getByRole('option', { name: 'Create a room' }).click();
    await page.getByRole('button', { name: 'Create room', exact: true }).click();
    await expect(page.getByText('Not sharing', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'More', exact: true }).click();
    if (close) {
      await page.getByRole('menuitem', { name: 'Close room' }).click();
      await page.getByRole('button', { name: 'Close room' }).click();
      await page.getByRole('button', { name: 'Back to conversation' }).click();
    } else {
      await page.getByRole('menuitem', { name: 'Leave room' }).click();
      await expect(page.getByRole('link', { name: 'Home, your room is still open' })).toBeVisible();
    }
    await expect(page).toHaveURL('/groups');
    await expect(chat).toBeInViewport();
    await expect(channelRow(page, name, 'general')).toHaveAttribute('aria-current', 'true');
  }
});

test('settings open the requested account controls, also from their old addresses', async ({ page }) => {
  await openCreator(page);
  await expect(page.getByText('Account recovery', { exact: true })).toHaveCount(0);
  await expect(page.getByText('Linked devices', { exact: true })).toHaveCount(0);
  const heading = (title: string) => page.getByRole('heading', { name: title, exact: true });
  for (const [old, section, title] of [
    ['/groups#devices', 'devices', 'Linked devices'], ['/settings#recovery', 'recovery', 'Account recovery'], ['/settings#blocks', 'privacy', 'Privacy'],
  ] as const) {
    await page.goto('about:blank');
    await page.goto(old);
    await expect(page).toHaveURL('/settings/' + section);
    await expect(heading(title)).toBeVisible();
  }
  const sections = page.getByRole('navigation', { name: 'Settings', exact: true });
  for (const [title, section, content] of [
    ['Account recovery', 'recovery', 'Recover an account here'], ['Linked devices', 'devices', 'Use the groups of another device'],
    ['Privacy', 'privacy', 'Blocked people'],
  ] as const) {
    await page.goto('/settings');
    await sections.getByRole('link', { name: title }).click();
    await expect(page).toHaveURL('/settings/' + section);
    await expect(page.getByRole('button', { name: 'Create', exact: true })).toHaveCount(0);
    await expect(heading(title)).toBeFocused();
    await expect(heading(content)).toBeInViewport();
  }
});

test('Settings names the group of each channel and saves notification changes', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await page.goto('/settings');
  await page.getByRole('navigation', { name: 'Settings', exact: true }).getByRole('link', { name: 'Notifications' }).click();
  const preference = page.getByRole('region', { name }).getByRole('combobox', { name: '#general' });
  await preference.selectOption('muted');
  await expect(preference).toHaveValue('muted');
  await groupTile(page, name).click();
  await messages(page).getByRole('button', { name: 'Notifications' }).click();
  await expect(page.getByRole('menuitemradio', { name: 'Muted' })).toBeChecked();
});

test('touch search opens the right general and keeps Send above a visual keyboard', async ({ browser, baseURL }) => {
  const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 390, height: 844 } });
  try {
    await openCreator(phone);
    const names = [randomUUID(), randomUUID()] as const;
    const rail = phone.getByRole('navigation', { name: 'Main navigation' });
    for (const name of names) {
      await createGroup(phone, name);
      await expect(tabs(phone)).toBeHidden();
      await phone.getByRole('button', { name: 'Back', exact: true }).tap();
      await expect(channelRow(phone, name, 'general')).toBeInViewport();
    }
    // The rail leads from group to group, so it stands beside their channels only.
    await expect(rail).toBeInViewport();
    await tabs(phone).getByRole('link', { name: 'Home' }).tap();
    await expect(rail).toHaveCount(0);
    const page = phone.getByRole('main');
    await expect(phone.locator('kbd').filter({ visible: true })).toHaveCount(0);
    await page.getByRole('button', { name: 'Join with a link or code' }).tap();
    const dialog = phone.getByRole('dialog', { name: /^(?:Search|Join with a link or code)$/u });
    const link = dialog.getByRole('combobox', { name: 'Link or code' });
    await expect(link).toBeFocused();
    await link.fill('bad link');
    await link.press('Enter');
    await expect(dialog.getByRole('alert')).toBeVisible();
    await expect(link).toHaveAttribute('aria-invalid', 'true');
    await dialog.getByRole('button', { name: 'Clear link or code' }).tap();
    await expect(link).toBeFocused();
    await expect(link).toHaveValue('');
    await expect(dialog.getByRole('alert')).toHaveCount(0);
    await phone.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await page.getByRole('button', { name: 'Search', exact: true }).tap();
    const search = dialog.getByRole('combobox', { name: 'Search' });
    await expect(search).toBeFocused();
    await dialog.getByRole('option', { name: 'Join with a link or code' }).tap();
    await expect(link).toBeFocused();
    await dialog.getByRole('button', { name: 'Back to search' }).tap();
    await expect(search).toBeFocused();
    await search.fill('No such channel');
    await dialog.getByRole('button', { name: 'Clear search' }).tap();
    await expect(search).toHaveValue('');
    await expect(search).toBeFocused();
    await dialog.getByRole('button', { name: 'Cancel' }).tap();
    await expect(dialog).toHaveCount(0);
    await page.getByRole('button', { name: 'Search', exact: true }).tap();
    await dialog.getByRole('option', { name: 'Join with a link or code' }).tap();
    await phone.keyboard.press('Escape');
    await expect(search).toBeFocused();
    await search.fill('#general');
    for (const name of names) await expect(dialog.getByRole('option', { name: 'general ' + name })).toBeVisible();
    await dialog.getByRole('option', { name: 'general ' + names[1] }).tap();
    const chat = messages(phone);
    await expect(chat).toContainText(names[1]);
    const input = composer(chat);
    const send = sendButton(chat);
    await expect(tabs(phone)).toBeHidden();
    await expect(rail).toBeHidden();
    await input.tap();
    await input.fill('Visible with keyboard');
    // Simulate a keyboard that shrinks only the visual viewport, leaving CSS
    // layout at 844px. The separate workspace test resizes the layout itself.
    await phone.evaluate(() => {
      const viewport = window.visualViewport!;
      Object.defineProperty(viewport, 'height', { configurable: true, value: 412 });
      viewport.dispatchEvent(new Event('resize'));
    });
    for (const element of [input, send]) {
      await expect.poll(async () => element.evaluate(node => {
        const { top, bottom } = node.getBoundingClientRect();
        return top >= 0 && bottom <= window.visualViewport!.height + 1;
      })).toBe(true);
    }
    await send.tap();
    await expect(messageWith(chat, 'Visible with keyboard')).toBeVisible();
    await phone.evaluate(() => {
      Reflect.deleteProperty(window.visualViewport!, 'height');
      window.visualViewport!.dispatchEvent(new Event('resize'));
    });
    await input.fill('Keep this draft');
    const notifications = chat.getByRole('button', { name: 'Notifications' });
    await notifications.tap();
    await phone.getByRole('menuitemradio', { name: 'Muted' }).tap();
    await notifications.tap();
    await expect(phone.getByRole('menuitemradio', { name: 'Muted' })).toBeChecked();
    await phone.keyboard.press('Escape');
    await expect(phone.getByRole('menu')).toHaveCount(0);
    await expect(input).toHaveValue('Keep this draft');
    // Back leads to where the search was opened. The list of channels is a tab.
    await chat.getByRole('button', { name: 'Back', exact: true }).tap();
    await expect(chat).toHaveCount(0);
    await expect(page.getByRole('heading', { name: 'Home' })).toBeVisible();
    await tabs(phone).getByRole('button', { name: 'Groups' }).tap();
    await channelRow(phone, names[1], 'general').tap();
    await expect(input).toHaveValue('Keep this draft');
    await expect(send).toBeInViewport({ ratio: 1 });
  } finally {
    await phone.close();
  }
});

test('each group reopens its own channel after reload and falls back when that channel is deleted', async ({ page }) => {
  await openCreator(page);
  const first = randomUUID();
  const second = randomUUID();
  await createGroup(page, first);
  await addChannel(page, first, 'plans');
  await expect(messages(page, 'plans')).toBeVisible();
  await createGroup(page, second);
  await addChannel(page, second, 'photos');
  await expect(messages(page, 'photos')).toBeVisible();
  await page.reload();
  for (const [group, channel] of [[first, 'plans'], [second, 'photos'], [first, 'plans']] as const) {
    await groupTile(page, group).click();
    await expect(channelRow(page, group, channel)).toHaveAttribute('aria-current', 'true');
    await expect(messages(page, channel)).toBeVisible();
  }
  const remove = async (channel: string) => {
    await groupSettings(page, first, 'Channels');
    await page.getByRole('button', { name: 'Options for ' + channel, exact: true }).click();
    await page.getByRole('menuitem', { name: 'Delete channel' }).click();
    await confirm(page, 'Delete channel');
    await groupTile(page, first).click();
  };
  await remove('plans');
  await expect(messages(page, 'general')).toBeVisible();
  await remove('general');
  // On servers where calls are disabled the sidebar row is plain text.
  await expect(page.getByRole('heading', { name: 'Lounge', level: 1, exact: true })).toBeVisible();
  await expect(callPanel(page)).toHaveCount(0);
});

test('leaving and rejoining a group reopens the channel selected on this device', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  await addChannel(page, group, 'plans');
  const friend = await browser.newPage({ baseURL });
  try {
    await start(friend, 'Mara');
    await joinGroup(friend, await invite(page, group));
    await channelRow(friend, group, 'plans').click();
    await expect(messages(friend, 'plans')).toBeVisible();
    await groupMenu(friend, group, 'Leave group');
    await confirm(friend, 'Leave group');
    await expect(groupTile(friend, group)).toHaveCount(0);
    await friend.reload();
    await joinGroup(friend, await invite(page, group), { channel: 'plans' });
    await expect(channelRow(friend, group, 'plans')).toHaveAttribute('aria-current', 'true');
  } finally {
    await friend.close();
  }
});

test('channel workspace keeps the composer in view and restores drafts across switches', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await addChannel(page, name, 'weekend');
  await expect(messages(page, 'weekend')).toBeVisible();
  const show = async (channel: string) => {
    await channelRow(page, name, channel).click();
    const chat = messages(page, channel);
    await expect(chat).toBeVisible();
    await expect(composer(chat)).toBeInViewport({ ratio: 1 });
    await expect(chat.getByRole('button', { name: 'Add an emoji', exact: true })).toBeInViewport({ ratio: 1 });
    return composer(chat);
  };
  const first = await show('general');
  await expect(first).toBeFocused();
  // Only what someone wrote brings the button that sends it.
  await expect(sendButton(messages(page))).toHaveCount(0);
  await first.fill('Send this');
  await expect(sendButton(messages(page))).toBeInViewport({ ratio: 1 });
  await first.press('Enter');
  await expect(page.getByRole('button', { name: 'Create', exact: true })).toHaveCount(0);
  await groupSettings(page, name, 'Channels');
  await expect(page.getByRole('button', { name: 'Options for general' })).toBeVisible();
  await expect(messages(page)).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(first).toBeInViewport();
  await expect(messageWith(messages(page), 'Send this')).toBeVisible();
  await first.fill('Save this');
  await first.press('Shift+Enter');
  await first.pressSequentially('for later');
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(sidebar(page, name)).toBeHidden();
  await messages(page).getByRole('button', { name: 'Back', exact: true }).click();
  await expect(sidebar(page, name)).toBeInViewport();
  const second = await show('weekend');
  await expect(second).toHaveValue('');
  await second.fill('Weekend draft');
  await page.goBack();
  await expect(await show('general')).toHaveValue('Save this\nfor later');
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await first.focus();
  await page.setViewportSize({ width: 390, height: 440 });
  await expect(first).toBeInViewport({ ratio: 1 });
  await expect(sendButton(messages(page))).toBeInViewport({ ratio: 1 });
});

test('create a group, join from another profile and revoke live access', async ({ page, browser, baseURL }) => {
  let delayRefresh = false;
  let release!: () => void;
  const resumed = new Promise<void>(resolve => { release = resolve; });
  let invitations = 0;
  await page.routeWebSocket('**/api/v1/groups*', socket => {
    const server = socket.connectToServer();
    socket.onMessage(async data => {
      const frame = typeof data === 'string' ? JSON.parse(data) as { command?: { type: string } } : undefined;
      if (delayRefresh && frame?.command?.type === 'list') await resumed;
      if (frame?.command?.type === 'createInvite') invitations++;
      server.send(data);
    });
  });
  await openCreator(page);
  const title = randomUUID();
  await createGroup(page, title);
  await addChannel(page, title, 'weekend');
  await groupSettings(page, title, 'Overview');
  const visible = page.getByRole('switch', { name: 'Show me as online' });
  // Creating a group asked for it already.
  await expect(visible).toBeChecked();
  // The switch changes only after the server commits consent.
  await visible.click();
  await expect(visible).not.toBeChecked();
  await visible.click();
  await expect(visible).toBeChecked();
  await groupSettings(page, title, 'Members');
  await expect(page.getByRole('main').getByText('Online', { exact: true })).toHaveCount(1);
  await groupSettings(page, title, 'Invitations');
  const create = page.getByRole('button', { name: 'Create and copy' });
  delayRefresh = true;
  await comeBack(page);
  try {
    // Everything stays usable while the server is slow. The command waits.
    await page.getByRole('radio', { name: '1 hour' }).check();
    await create.click();
    await expect(create).toHaveAttribute('aria-busy', 'true');
    await expect(channelRow(page, title, 'weekend')).toHaveCount(0);
    await expect(page.getByRole('navigation', { name: 'Settings of ' + title })).toBeVisible();
    expect(invitations).toBe(0);
  } finally {
    release();
  }
  const link = await invitationLink(page).innerText();
  expect(invitations).toBe(1);
  const friend = await browser.newPage({ baseURL });
  try {
    await start(friend, 'Mara');
    await friend.getByRole('button', { name: 'Join with a link or code' }).click();
    await friend.getByRole('combobox', { name: 'Link or code' }).fill(link);
    await friend.getByRole('option', { name: 'Review this invitation' }).click();
    await expect(friend).toHaveURL('/groups');
    const review = invitationReview(friend);
    await expect(review.getByRole('heading', { name: 'Rowan invited you to ' + title })).toBeVisible();
    await expect(review.getByText('1 member', { exact: true })).toBeVisible();
    const weekend = channelRow(friend, title, 'weekend');
    await expect(weekend).toHaveCount(0);
    await review.getByRole('button', { name: 'Join group', exact: true }).click();
    await expect(weekend).toBeVisible();
    await friend.reload();
    await expect(weekend).toBeVisible();
    await openAddGroup(friend);
    await expect(friend.getByText(/Whoever runs this server decides who can create one/u)).toBeVisible();
    await expect(friend.getByRole('button', { name: 'Create', exact: true })).toHaveCount(0);
    await expect(friend.getByLabel('Group name', { exact: true })).toHaveCount(0);
    await groupTile(friend, title).click();
    const members = friend.getByRole('complementary', { name: 'Members' });
    await expect(members.getByRole('group', { name: 'Online, 2' }).getByRole('button', { name: 'Rowan' })).toBeVisible();
    await members.getByRole('button', { name: 'Rowan' }).click();
    await friend.getByRole('dialog', { name: 'Rowan' }).getByRole('button', { name: 'Block', exact: true }).click();
    await confirm(friend, 'Block Rowan');
    await friend.reload();
    await expect(members.getByRole('group', { name: 'Offline, 1' }).getByRole('button', { name: 'Rowan' })).toBeVisible();
    await expect(members.getByRole('group', { name: 'Online, 1' }).getByRole('button', { name: 'Mara' })).toBeVisible();
    await members.getByRole('button', { name: 'Rowan' }).click();
    await expect(friend.getByRole('dialog', { name: 'Rowan' }).getByText('Blocked', { exact: true })).toBeVisible();
    await friend.goto('/settings/privacy');
    await friend.getByRole('button', { name: 'Unblock Rowan' }).click();
    await confirm(friend, 'Unblock');
    await expect(friend.getByText('You haven’t blocked anyone.')).toBeVisible();
    await groupTile(friend, title).click();
    await expect(weekend).toBeVisible();
    await ban(page, title, 'Mara');
    await groupSettings(page, title, 'Banned');
    await expect(page.getByRole('button', { name: 'Unban Mara' })).toBeVisible();
    await expect(goneGroup(friend)).toBeVisible();
    await expect(weekend).toHaveCount(0);
    await expect(groupTile(friend, title)).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('attachment transfer checks content, preserves drafts and retires deleted previews', async ({ page, browser, baseURL }) => {
  test.setTimeout(65_000);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const link = await invite(page, name);
  const friend = await browser.newPage({ baseURL, viewport: { width: 390, height: 844 }, hasTouch: true });
  try {
    await start(friend, 'Mara');
    await joinGroup(friend, link);
    const general = channelRow(page, name, 'general');
    const chat = messages(page);
    const recipient = messages(friend);
    await composer(chat).fill('Draft stays here');
    await expect(general).toHaveAttribute('aria-current', 'true');
    await general.click();
    await expect(composer(chat)).toHaveValue('Draft stays here');
    await expect(chat).toBeInViewport();
    await composer(chat).fill('');
    const input = chat.getByLabel('Choose a file');
    await input.setInputFiles({ name: 'bad.png', mimeType: 'image/png', buffer: Buffer.from('not an image') });
    const disclosure = chat.getByText(/now and later, and whoever runs the server, can open the file for 7 days\./u);
    await expect(disclosure).toBeVisible();
    await sendButton(chat).click();
    await expect(chat.getByRole('alert').getByText(/Check the file contents/u)).toBeVisible();
    await expect(disclosure).toBeVisible();
    await chat.getByRole('button', { name: 'Remove file' }).click();
    const data = await page.evaluate(() => {
      const canvas = document.createElement('canvas');
      canvas.width = 640;
      canvas.height = 320;
      const ctx = canvas.getContext('2d')!;
      ctx.fillStyle = 'green';
      ctx.fillRect(0, 0, 640, 320);
      ctx.fillStyle = 'white';
      for (let x = 0; x < 500; x += 16) ctx.fillText('Clarity', x, x / 2);
      return canvas.toDataURL();
    });
    const png = Buffer.from(data.split(',')[1]!, 'base64');
    expect(png.length).toBeGreaterThan(4096);
    // The text and the file are one draft. It waits while you look elsewhere,
    // and Send sends both.
    await composer(chat).fill('Look at this');
    await input.setInputFiles({ name: 'game.png', mimeType: 'image/png', buffer: png });
    await expect(chat.getByRole('img', { name: 'game.png' })).toBeVisible();
    await chat.getByRole('button', { name: 'Remove file' }).click();
    await expect(composer(chat)).toHaveValue('Look at this');
    // Use a real clipboard event without touching the system clipboard.
    await composer(chat).evaluate((box, url) => {
      const clipboardData = new DataTransfer();
      const bytes = Uint8Array.from(atob(url.split(',')[1]!), char => char.charCodeAt(0));
      clipboardData.items.add(new File([bytes], 'blob', { type: 'image/png' }));
      box.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }));
    }, data);
    await expect(chat.getByRole('img', { name: 'Pasted image.png' })).toBeVisible();
    await expect(recipient.getByRole('button', { name: 'Open Pasted image.png' })).toHaveCount(0);
    await addChannel(page, name, 'plans');
    const plans = messages(page, 'plans');
    await expect(composer(plans)).toHaveValue('');
    await expect(plans.getByText('Pasted image.png')).toHaveCount(0);
    await general.click();
    await expect(composer(chat)).toHaveValue('Look at this');
    await expect(chat.getByText('Pasted image.png')).toBeVisible();
    await sendButton(chat).click();
    await expect(chat.getByText('File shared.')).toBeVisible();
    await expect(composer(chat)).toHaveValue('');
    await expect(messageWith(recipient, 'Look at this')).toBeVisible({ timeout: 12_000 });
    // The picture comes from this server alone, so it loads without a question.
    const picture = { name: 'Open Pasted image.png' };
    const preview = recipient.getByRole('button', picture).locator('canvas');
    await expect(preview).toBeVisible({ timeout: 12_000 });
    await expect(preview).toHaveAttribute('width', '384');
    expect(await preview.evaluate(node => (node as HTMLCanvasElement).getContext('2d')!.getImageData(8, 128, 1, 1).data[1])).toBeGreaterThan(100);
    expect(await preview.evaluate(node => node.getBoundingClientRect().right)).toBeLessThanOrEqual(390);
    // Large, it is the original.
    await recipient.getByRole('button', picture).tap();
    const viewer = friend.getByRole('dialog', { name: 'Pasted image.png' });
    await expect(viewer.locator('canvas')).toHaveAttribute('width', '640');
    const downloading = friend.waitForEvent('download');
    await viewer.getByRole('button', { name: 'Download Pasted image.png' }).tap();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe('Pasted image.png');
    const stream = await download.createReadStream();
    const output: Buffer[] = [];
    for await (const chunk of stream) output.push(chunk as Buffer);
    expect(Buffer.concat(output).equals(png)).toBe(true);
    await download.delete();
    await friend.keyboard.press('Escape');
    await expect(viewer).toHaveCount(0);
    await expect(preview).toBeVisible();
    await messageMenu(chat.getByRole('article').filter({ has: page.getByRole('button', picture) }), 'Delete');
    await confirm(page, 'Delete message');
    await expect(preview).toHaveCount(0, { timeout: 12_000 });
    await expect(recipient.getByRole('button', picture)).toHaveCount(0);
    await expect(messageWith(recipient, 'Look at this')).toBeVisible();
    await input.setInputFiles({ name: 'plans.txt', mimeType: 'text/plain', buffer: Buffer.from('Game night') });
    await sendButton(chat).click();
    await expect(recipient.getByText('plans.txt')).toBeVisible({ timeout: 12_000 });
    await expect(recipient.getByRole('button', { name: 'Show image' })).toHaveCount(0);
    const textDownload = friend.waitForEvent('download', { timeout: 12_000 });
    await recipient.getByRole('button', { name: 'Download plans.txt' }).click();
    const notes = await textDownload;
    expect(notes.suggestedFilename()).toBe('plans.txt');
    const chunks: Buffer[] = [];
    for await (const chunk of await notes.createReadStream()) chunks.push(chunk as Buffer);
    expect(Buffer.concat(chunks).toString()).toBe('Game night');
    await notes.delete();
    await ban(page, name, 'Mara');
    await expect(goneGroup(friend)).toBeVisible();
    await expect(recipient).toHaveCount(0);
    await expect(friend.getByText('plans.txt')).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('a GIF goes out once with a press, has its place before it is there, and plays until someone stops it', async ({ page, browser, baseURL }) => {
  test.setTimeout(60_000);
  const gifs = await startGifService(Number(new URL(process.env.CLARITY_TEST_GIFS!).port));
  const friend = await browser.newPage({ baseURL });
  const asked: string[] = [];
  for (const someone of [page, friend]) someone.on('request', request => asked.push(request.url()));
  // The connection can end when the server has a message, but nobody knows.
  let lose = false;
  await page.routeWebSocket('**/api/v1/groups*', socket => {
    const server = socket.connectToServer();
    let lost = false;
    socket.onMessage(data => {
      if (lose && typeof data === 'string' && data.includes('"postMessage"')) [lose, lost] = [false, true];
      server.send(data);
    });
    server.onMessage(data => {
      if (lost) void socket.close({ code: 1011 });
      else socket.send(data);
    });
  });
  try {
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    const token = await invite(page, name);
    await start(friend, 'Mara');
    await joinGroup(friend, token);
    const chat = messages(page), theirs = messages(friend);
    await say(chat, 'Who has the boat?');
    await composer(chat).fill('Not yet');
    await messageMenu(messageWith(chat, 'Who has the boat?'), 'Reply');
    const add = chat.getByRole('button', { name: 'Add a GIF' });
    const panel = page.getByRole('dialog', { name: 'GIFs' });
    await add.click();
    await expect(panel.getByRole('heading', { name: 'Trending' })).toBeVisible();
    await page.keyboard.type('takes its time');
    // Pressed twice, and before there is a picture of it.
    await panel.getByRole('button', { name: 'GIF: Odd one that takes its time' }).dblclick();
    await expect(panel).toHaveCount(0);
    await expect(composer(chat)).toBeFocused();
    await expect(composer(chat)).toHaveValue('Not yet');
    const place = theirs.locator('.gif');
    await expect(place).toHaveCount(1, { timeout: 12_000 });
    await expect(theirs.getByRole('article').last()).toContainText('Rowan Who has the boat?');
    const before = await place.boundingBox();
    expect(before).toMatchObject({ width: 360, height: 270 });
    gifs.release();
    await expect.poll(() => place.locator('img').evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth)).toBe(360);
    expect(await place.boundingBox()).toEqual(before);

    /** Whether something changes on screen in the time of a few of its pictures. */
    const moves = async () => {
      const first = await place.first().screenshot();
      await friend.waitForTimeout(400);
      return !first.equals(await place.first().screenshot());
    };
    const slow = (state: string) => theirs.getByRole('button', { name: 'GIF: Odd one that takes its time, ' + state });
    await friend.mouse.move(0, 0);
    await expect.poll(moves).toBe(true);
    await slow('playing').press('Enter');
    await expect(slow('stopped')).toBeVisible();
    expect(await moves()).toBe(false);
    await slow('stopped').press('Enter');
    await expect.poll(moves).toBe(true);
    await friend.emulateMedia({ reducedMotion: 'reduce' });

    await add.click();
    await page.keyboard.type('otter');
    lose = true;
    await page.route('**/gifs/file/otter-waves.gif?*', route => route.abort());
    await panel.getByRole('button', { name: 'GIF: Otter waves' }).click();
    await expect(chat.getByRole('alert')).toContainText('Not sent. The connection was lost.');
    // The picture did not come either, but only the message is to be tried again.
    const unsent = chat.locator('.message--outgoing');
    await expect(unsent.getByText('This GIF is gone or can’t be loaded')).toBeVisible();
    await expect(unsent.getByRole('button', { name: 'Try again' })).toHaveCount(1);
    await expect(place).toHaveCount(2, { timeout: 12_000 });
    // It has the same place, and moves only for someone who wants that.
    await expect(theirs.getByRole('button', { name: 'GIF: Otter waves, stopped' })).toBeVisible();
    await expect(async () => {
      await unsent.getByRole('button', { name: 'Try again' }).click({ timeout: 1000 });
      await expect(chat.getByRole('alert')).toHaveCount(0, { timeout: 2000 });
    }).toPass({ timeout: 15_000 });
    await expect(chat.locator('.gif')).toHaveCount(2);
    await expect(composer(chat)).toHaveValue('Not yet');
    // What a link says about the size can be wrong. The picture keeps to its place all the same.
    await say(chat, 'That is all https://media.gifsnap.com/gifs/dog-waves.gif#1600x80');
    await expect(messageWith(theirs, 'That is all')).toBeVisible();
    await expect(theirs.getByRole('article')).toHaveCount(4);
    for (const all of [chat, theirs])
      await expect.poll(() => all.locator('.gif').last().locator('[data-shown]').boundingBox()).toMatchObject({ width: 400, height: 44 });

    // Only the server of the group hears of any of this, and no address says what someone looked for.
    expect(new Set(asked.map(url => new URL(url).hostname))).toEqual(new Set([new URL(baseURL!).hostname]));
    expect(asked.filter(url => url.includes('/gifs/')).length).toBeGreaterThan(4);
    const kept = await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }]));
    for (const word of ['takes', 'otter']) {
      expect(asked.filter(url => new URL(url).search.toLowerCase().includes(word))).toEqual([]);
      expect(kept.toLowerCase()).not.toContain(word);
    }
  } finally {
    await friend.close();
    await gifs.stop();
  }
});

test('Enter in the GIF search sends nothing, the focus shows on top of a GIF, and a low window has room for one', async ({ page }) => {
  const gifs = await startGifService(Number(new URL(process.env.CLARITY_TEST_GIFS!).port));
  try {
    await openCreator(page);
    await createGroup(page, randomUUID());
    const chat = messages(page), panel = page.getByRole('dialog', { name: 'GIFs' });
    await chat.getByRole('button', { name: 'Add a GIF' }).click();
    await page.keyboard.type('otter');
    const first = panel.getByRole('button', { name: 'GIF: Otter waves' });
    await expect(first.locator('[data-shown]')).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(first).toBeFocused();
    await expectRing(first);
    await expect(chat.locator('.gif')).toHaveCount(0);

    // Too soon, it would be the same press.
    await expect(async () => {
      await page.keyboard.press('Enter');
      await expect(panel).toHaveCount(0, { timeout: 200 });
    }).toPass();
    const sent = chat.getByRole('article').getByRole('button', { name: /^GIF: Otter waves/ });
    await sent.focus();
    await expectRing(sent);

    // This is a window at 400 %. It is low, and the panel is there for its GIFs.
    await page.setViewportSize({ width: 320, height: 200 });
    await chat.getByRole('button', { name: 'Add a GIF' }).click();
    await expect(panel.getByRole('button', { name: /^GIF: / }).first()).toBeInViewport({ ratio: 0.3 });
  } finally { await gifs.stop(); }
});

test('Jump to latest returns a scrolled reader to the tail without losing the draft', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await addChannel(page, name, 'planning');
  await channelRow(page, name, 'general').click();
  // Few messages fill a low window.
  await page.setViewportSize({ width: 1280, height: 340 });
  const chat = messages(page);
  const draft = composer(chat);
  const list = chat.locator('.history__scroll');
  for (let i = 1; i <= 7; i++) {
    await say(chat, 'Round ' + i);
    await expect(messageWith(chat, 'Round ' + i)).toBeVisible();
  }
  await draft.fill('Unsent strategy');
  const distance = () => list.evaluate(node => node.scrollHeight - node.clientHeight - node.scrollTop);
  const scrollUp = async () => {
    await list.evaluate(node => { node.scrollTop = 0; });
    expect(await distance()).toBeGreaterThan(50);
  };
  const latest = chat.getByRole('button', { name: 'Jump to latest' });
  await expect(latest).toHaveCount(0);
  await scrollUp();
  await expect(latest).toBeVisible();
  await channelRow(page, name, 'planning').click();
  await expect(messages(page, 'planning')).toBeVisible();
  await channelRow(page, name, 'general').click();
  await expect(draft).toHaveValue('Unsent strategy');
  await expect.poll(() => list.evaluate(node => node.scrollTop)).toBe(0);
  await latest.click();
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await chat.getByRole('button', { name: 'Search messages' }).click();
  const search = chat.getByRole('searchbox', { name: 'Search messages' });
  await search.fill('Round');
  await search.press('Enter');
  await expect(chat.getByText(/Results for/)).toBeVisible();
  await expect(messageWith(chat, 'Round 1')).toHaveCount(1);
  await scrollUp();
  await chat.getByRole('button', { name: 'Close search' }).click();
  await expect(chat.getByText(/Results for/)).toHaveCount(0);
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await expect(draft).toHaveValue('Unsent strategy');
});

test('a throttled history read keeps the page and the draft, and retry never posts it', async ({ page }) => {
  let throttle = false;
  let posts = 0;
  await page.routeWebSocket('**/api/v1/groups*', socket => {
    const server = socket.connectToServer();
    socket.onMessage(data => {
      const frame = typeof data === 'string'
        ? JSON.parse(data) as { requestId: number; command?: { type: string } } : undefined;
      if (frame?.command?.type === 'postMessage') {
        posts++;
        setTimeout(() => server.send(data), 500);
        return;
      }
      if (throttle && frame?.command?.type === 'history') {
        throttle = false;
        socket.send(JSON.stringify({ requestId: frame.requestId, result: { type: 'error', error: 'rateLimited' } }));
        return;
      }
      server.send(data);
    });
    // The roster tells of something that somebody did here, so the page is read again.
    server.onMessage(data => { socket.send(throttle ? String(data).replace(/"activity":\d+/gu, '"activity":77') : data); });
  });
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const chat = messages(page);
  const draft = composer(chat);
  await draft.fill('Confirmed post');
  await sendButton(chat).click();
  // Waiting for the server never takes the keyboard away from the composer.
  await expect(chat.getByText('Sending…', { exact: true })).toBeVisible();
  await page.keyboard.type('and more');
  const confirmed = messageWith(chat, 'Confirmed post');
  await expect(confirmed).toBeVisible();
  await expect(chat.getByText('Sending…', { exact: true })).toHaveCount(0);
  await expect(draft).toBeFocused();
  await expect(draft).toHaveValue('and more');
  await draft.fill('Next draft');
  // A throttled read that nobody asked for keeps the page and says nothing.
  const retry = chat.getByRole('button', { name: 'Try again' });
  throttle = true;
  await comeBack(page);
  await expect.poll(() => throttle, { timeout: 12_000 }).toBe(false);
  await expect(confirmed).toBeVisible();
  await expect(retry).toHaveCount(0);
  await expect(sendButton(chat)).toBeEnabled();
  // One that someone asked for says so beside the page and offers a retry.
  await chat.getByRole('button', { name: 'Search messages' }).click();
  const search = chat.getByRole('searchbox', { name: 'Search messages' });
  await search.fill('Confirmed');
  await search.press('Enter');
  await expect(chat.getByText(/Results for/)).toBeVisible();
  throttle = true;
  await chat.getByRole('button', { name: 'Close search' }).click();
  await expect(chat.getByRole('alert').getByText(/New messages didn’t load\./)).toBeVisible();
  await expect(confirmed).toBeVisible();
  await expect(draft).toHaveValue('Next draft');
  await draft.fill('Unsent revision');
  await retry.click();
  await expect(chat.getByRole('alert')).toHaveCount(0);
  await expect(chat.getByText(/Results for/)).toHaveCount(0);
  await expect(confirmed).toBeVisible();
  await expect(draft).toHaveValue('Unsent revision');
  await expect(sendButton(chat)).toBeEnabled();
  expect(posts).toBe(1);
});

test('a roster push refreshes the latest page without polling or losing a draft', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const link = await invite(page, name);
  const friend = await browser.newPage({ baseURL });
  try {
    await start(friend, 'Mara');
    // First allow pushes, then isolate a solicited refresh on the same
    // socket. Fallback intervals cannot deliver messages in either case.
    let pushes = true;
    await friend.routeWebSocket(/\/api\/v1\/groups\?/, socket => {
      const server = socket.connectToServer();
      server.onMessage(data => {
        if (!pushes && typeof data === 'string' && (JSON.parse(data) as { requestId?: number }).requestId === 0) return;
        socket.send(data);
      });
    });
    await friend.addInitScript(() => { Object.defineProperty(window, 'setInterval', { value: () => 0 }); });
    await friend.goto('/groups');
    await joinGroup(friend, link);
    const recipient = messages(friend);
    const draft = composer(recipient);
    await draft.fill('Still typing');
    const sender = messages(page);
    // A phone with its keyboard open.
    await friend.setViewportSize({ width: 390, height: 300 });
    const history = recipient.locator('.history__scroll');
    for (const text of ['First push', 'Second push', 'Third push']) {
      await composer(sender).fill(text);
      const started = performance.now();
      await sendButton(sender).click();
      await expect(messageWith(recipient, text)).toBeVisible();
      console.log('Push to visible ms', Math.round(performance.now() - started));
      await expect(draft).toHaveValue('Still typing');
    }
    await history.evaluate(node => { node.scrollTop = 0; });
    expect(await history.evaluate(node => node.scrollHeight - node.clientHeight)).toBeGreaterThan(50);
    await say(sender, 'While reading');
    await expect(messageWith(recipient, 'While reading')).toBeAttached();
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    pushes = false;
    await expect(draft).toBeEnabled();
    await say(sender, 'Requested refresh');
    await expect(messageWith(sender, 'Requested refresh')).toBeVisible();
    const message = messageWith(recipient, 'Requested refresh');
    await expect(message).toHaveCount(0);
    await comeBack(friend);
    await expect(message).toBeAttached();
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    await expect(draft).toHaveValue('Still typing');
    // An edit changes no unread count. Coming back must still fetch the page.
    await messageMenu(messageWith(sender, 'Requested refresh'), 'Edit');
    await sender.getByRole('textbox', { name: 'Edit message' }).fill('Edited without a push');
    await sender.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(messageWith(sender, 'Edited without a push')).toBeVisible();
    await expect(message).toBeAttached();
    await comeBack(friend);
    await expect(messageWith(recipient, 'Edited without a push')).toBeAttached();
    await expect(message).toHaveCount(0);
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    await expect(draft).toHaveValue('Still typing');
  } finally {
    await friend.close();
  }
});

test('any emoji goes into a message and under it, and others see it at once without asking for it twice', async ({ page, browser, baseURL }) => {
  test.setTimeout(60_000);
  const friend = await browser.newPage({ baseURL });
  /** How often each of them read the messages, apart from the one time that
   * goes with every roster they ask for. */
  const reads = { own: 0, friend: 0 };
  for (const [who, whose] of [['own', page], ['friend', friend]] as const) {
    whose.on('websocket', socket => socket.on('framesent', ({ payload }) => {
      if (String(payload).includes('"type":"history"')) reads[who]++;
      if (String(payload).includes('"type":"list"')) reads[who]--;
    }));
  }
  try {
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    const token = await invite(page, name);
    await start(friend, 'Mara');
    await friend.goto('/groups');
    await joinGroup(friend, token);
    const chat = messages(page);
    const box = composer(chat);
    await box.click();
    await page.keyboard.type('Ha :joy: at 10:30 http://a.b :rock');
    const list = chat.getByRole('listbox', { name: 'Emoji' });
    await expect(list.getByRole('option', { selected: true })).toHaveText('\u{1faa8} Rock');
    await page.keyboard.press('Enter');
    await expect(box).toHaveValue('Ha \u{1f602} at 10:30 http://a.b \u{1faa8} ');
    await expect(list).toHaveCount(0);
    await page.keyboard.press('ControlOrMeta+z');
    await expect(box).toHaveValue('Ha \u{1f602} at 10:30 http://a.b :rock');
    await box.fill('First \u{1f602}');
    await sendButton(chat).click();
    // Nothing to send, and no button for it.
    await expect(sendButton(chat)).toHaveCount(0);
    const here = messageWith(chat, 'First'), there = messageWith(messages(friend), 'First');
    await expect(there).toBeVisible();
    // What the new message led to is over.
    await friend.waitForTimeout(1_500);

    const before = { ...reads };
    await (await messageTools(here)).getByRole('button', { name: 'Add reaction' }).click();
    const panel = page.getByRole('dialog', { name: 'Reactions' });
    await expect(panel.getByRole('searchbox', { name: 'Search emoji' })).toBeFocused();
    await page.keyboard.type('fire');
    await page.keyboard.press('Enter');
    await expect(panel).toHaveCount(0);
    await expect(reactions(here)).toHaveAccessibleName('Fire, 1: you');
    await expect(reactions(there)).toHaveAccessibleName('Fire, 1: Rowan', { timeout: 3_000 });
    // Longer than an older server would let a page stand.
    await friend.waitForTimeout(6_000);
    expect(reads.friend - before.friend).toBeLessThanOrEqual(1);
    expect(reads.own - before.own).toBeLessThanOrEqual(0);
    await reactions(there).click();
    await expect(reactions(here)).toHaveAccessibleName('Fire, 2: you and Mara', { timeout: 3_000 });
    await reactions(here).hover();
    await expect(page.getByRole('tooltip')).toHaveText('\u{1f525} You and Mara');
  } finally {
    await friend.close();
  }
});

test('one message at a time shows its tools, with the reactions that this browser keeps for it', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const chat = messages(page);
  await say(chat, 'First');
  await say(chat, 'Second');
  const first = messageWith(chat, 'First'), second = messageWith(chat, 'Second');
  const shown = () => chat.locator('.message__tools').evaluateAll(list => list.map(node => getComputedStyle(node).visibility === 'visible' && getComputedStyle(node).opacity === '1'));
  await second.hover();
  await expect.poll(shown).toEqual([false, true]);
  // The pointer stays there, and the keyboard goes to the other one.
  await second.focus();
  await page.keyboard.press('ArrowUp');
  await expect(first).toBeFocused();
  await expect.poll(shown).toEqual([true, false]);
  await first.getByRole('button', { name: 'Red heart' }).focus();
  const hint = page.getByRole('tooltip');
  await expect(hint).toHaveText('Red heart');
  await page.mouse.move(0, 0);
  await second.hover();
  await expect.poll(shown).toEqual([false, true]);
  await expect(hint).toBeHidden();

  await (await messageTools(second)).getByRole('button', { name: 'Add reaction' }).click();
  const panel = page.getByRole('dialog', { name: 'Reactions' });
  await panel.getByRole('button', { name: 'Edit', exact: true }).click();
  // A low window, as when someone zooms in, leaves two lines to choose from at least.
  const size = page.viewportSize()!;
  await page.setViewportSize({ width: 640, height: 400 });
  await expect.poll(async () => (await panel.locator('.ui-picker__list').boundingBox())!.height).toBeGreaterThan(80);
  await expect(panel).toBeInViewport({ ratio: 1 });
  await page.setViewportSize(size);
  // The panel lies above the page, and so do its hints.
  await panel.getByRole('button', { name: 'Take out Red heart' }).hover();
  await expect(hint).toHaveText('Take out Red heart');
  await panel.getByRole('button', { name: 'Take out Red heart' }).click();
  await panel.getByRole('searchbox').fill('rocket');
  await panel.getByRole('button', { name: 'Rocket', exact: true }).click();
  await panel.getByRole('button', { name: 'Done' }).click();
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await page.reload();
  await showGroup(page, name);
  const tools = await messageTools(second);
  await expect(tools.getByRole('button', { name: 'Red heart' })).toHaveCount(0);
  await tools.getByRole('button', { name: 'Rocket' }).click();
  await expect(reactions(second)).toHaveAccessibleName('Rocket, 1: you');
});

test('someone who presses everything twice picks one emoji, and nothing that the panel lay over', async ({ page }) => {
  await openCreator(page);
  await createGroup(page, randomUUID());
  const chat = messages(page);
  for (const text of ['One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven']) await say(chat, text);
  /** With the moment in between in which the page shows what is there now. */
  const pressTwice = async (target: typeof chat) => {
    const { x, y, width, height } = (await target.boundingBox())!;
    for (const pause of [100, 500]) {
      await page.mouse.click(x + width / 2, y + height / 2);
      await page.waitForTimeout(pause);
    }
  };
  // The smile comes to where "Send" was.
  await composer(chat).fill('Eight');
  await pressTwice(sendButton(chat));
  const emoji = page.getByRole('dialog', { name: 'Emoji' });
  await expect(emoji).toHaveCount(0);
  await chat.getByRole('button', { name: 'Add an emoji' }).click();
  await pressTwice(emoji.getByRole('button', { name: 'Grinning face', exact: true }));
  await expect(composer(chat)).toHaveValue('\u{1f600}');
  await expect(composer(chat)).toBeFocused();
  // Keys are for the text at once.
  await chat.getByRole('button', { name: 'Add an emoji' }).click();
  await page.keyboard.type('fire');
  await page.keyboard.press('Enter');
  await page.keyboard.type(' yes');
  await expect(composer(chat)).toHaveValue('\u{1f600}\u{1f525} yes');

  const last = messageWith(chat, 'Eight');
  await (await messageTools(last)).getByRole('button', { name: 'Add reaction' }).click();
  const panel = page.getByRole('dialog', { name: 'Reactions' });
  // "Done" comes where "Edit" was, and the other way around.
  await pressTwice(panel.getByRole('button', { name: 'Edit', exact: true }));
  await pressTwice(panel.getByRole('button', { name: 'Done', exact: true }));
  await expect(panel.getByRole('button', { name: 'Edit', exact: true })).toBeVisible();
  // Here the list lies over the tools of another message.
  await pressTwice(messageWith(chat, 'Four').getByRole('button', { name: 'Red heart', includeHidden: true }));
  await expect(panel).toHaveCount(0);
  await expect(reactions(last)).toHaveCount(1);
  await expect(reactions(chat)).toHaveCount(1);
});

/** A finger on a phone, which is broader than the tip of a pointer. It stays for as long as you say. */
async function fingerOn(phone: Page) {
  const touch = await phone.context().newCDPSession(phone);
  return async (x: number, y: number, ms = 0) => {
    await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, radiusX: 12, radiusY: 12 }] });
    await phone.waitForTimeout(ms);
    await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
}

test('a finger reacts from the menu of a message, and reads who did', async ({ browser, baseURL }) => {
  const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 390, height: 664 } });
  try {
    await openCreator(phone);
    await createGroup(phone, randomUUID());
    const chat = messages(phone);
    for (const text of ['Who drives?', 'I can', 'Then I bring the map', 'And the oranges', 'Nine thirty', 'At the car park', 'See you']) await say(chat, text);
    const first = messageWith(chat, 'Who drives?');
    await first.scrollIntoViewIfNeeded();
    const finger = await fingerOn(phone);
    const hold = async (target: typeof first) => {
      const { x, y, width, height } = (await target.boundingBox())!;
      await finger(x + width / 2, y + height / 2, 700);
    };
    await hold(first.locator('.message__text'));
    const menu = phone.getByRole('menu');
    await expect(menu.getByRole('menuitemcheckbox')).toHaveCount(3);
    await menu.getByRole('menuitem', { name: 'Add reaction' }).tap();
    // It takes the lower half, without a keyboard, and the message stays in view above it.
    const panel = phone.getByRole('dialog', { name: 'Reactions' });
    await expect(panel.getByRole('searchbox')).not.toBeFocused();
    const { x, y, width, height } = (await panel.boundingBox())!;
    expect([x, width, Math.round(y + height)]).toEqual([0, 390, 664]);
    expect(Math.round(height)).toBe(332);
    // The last column is not cut off.
    expect(await panel.locator('.ui-picker__list').evaluate(list => list.scrollWidth - list.clientWidth)).toBe(0);
    await expect.poll(async () => {
      const box = (await first.boundingBox())!;
      return box.y >= 0 && box.y + box.height <= y;
    }).toBe(true);
    await panel.getByRole('group', { name: 'Smileys & Emotion' }).getByRole('button', { name: 'Grinning face', exact: true }).tap();
    await expect(panel).toHaveCount(0);
    const chip = reactions(first);
    await expect(chip).toHaveAccessibleName('Grinning face, 1: you');
    // A long press names who it was, and neither takes it back nor opens the menu.
    await hold(chip);
    await expect(phone.getByRole('tooltip')).toHaveText('\u{1f600} You');
    await expect(menu).toHaveCount(0);
    await expect(chip).toHaveAttribute('aria-pressed', 'true');
    await chip.tap();
    await expect(chip).toHaveCount(0);
    // The small button after the chips needs no pointer, also under the last message.
    const last = messageWith(chat, 'See you');
    await hold(last.locator('.message__text'));
    await menu.getByRole('menuitemcheckbox', { name: 'Thumbs up' }).tap();
    await expect(reactions(last)).toHaveAccessibleName('Thumbs up, 1: you');
    const more = last.getByRole('list', { name: 'Reactions' }).getByRole('button', { name: 'Add reaction' });
    await expect(more.locator('..')).toHaveCSS('opacity', '1');
    await more.tap();
    await expect(panel).toBeVisible();
  } finally {
    await phone.close();
  }
});

test('a finger means what it is on, above the reactions and beside the open panel', async ({ browser, baseURL }) => {
  const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 390, height: 664 } });
  try {
    await openCreator(phone);
    await createGroup(phone, randomUUID());
    const chat = messages(phone);
    await say(chat, 'Who drives?');
    const message = messageWith(chat, 'Who drives?');
    const finger = await fingerOn(phone);
    /** Touches the words, somewhere between their top and their bottom. */
    const touch = async (part: number, ms?: number) => {
      const { x, y, height } = (await message.locator('.message__text').boundingBox())!;
      await finger(x + 20, y + height * part, ms);
    };
    await touch(0.5, 700);
    const quick = phone.getByRole('menu').getByRole('menuitemcheckbox');
    for (const item of await quick.all()) {
      const size = (await item.boundingBox())!;
      expect(Math.min(size.width, size.height)).toBeGreaterThanOrEqual(44);
    }
    await quick.first().tap();
    const chip = reactions(message);
    await expect(chip).toHaveAccessibleName('Thumbs up, 1: you');
    // The name lies right above the words, and the reaction right below.
    for (const part of [0.1, 0.5, 0.9]) {
      await touch(part);
      await phone.waitForTimeout(100);
      await expect(chip).toHaveAttribute('aria-pressed', 'true');
      await expect(phone.locator('.ui-popup')).toHaveCount(0);
    }

    for (const size of [{ width: 390, height: 664 }, { width: 844, height: 390 }]) {
      await phone.setViewportSize(size);
      const last = 'Five at ' + size.width;
      await composer(chat).fill('One\nTwo\nThree\nFour\n' + last);
      await chat.getByRole('button', { name: 'Add an emoji' }).tap();
      await expect(phone.getByRole('dialog', { name: 'Emoji' })).toBeVisible();
      await sendButton(chat).tap();
      await expect(phone.getByRole('dialog', { name: 'Emoji' })).toHaveCount(0);
      await expect(messageWith(chat, last)).toBeVisible();
      await expect(composer(chat)).toHaveValue('');
    }

    // The phone lies on its side. No message has room above the panel, so the way to the newest one goes too.
    await message.scrollIntoViewIfNeeded();
    const newest = chat.getByRole('button', { name: 'Jump to latest' });
    await expect(newest).toBeInViewport();
    await chat.getByRole('button', { name: 'Add an emoji' }).tap();
    await expect(newest).not.toBeInViewport();
  } finally {
    await phone.close();
  }
});

test('what belongs to a message fits a narrow pane, a low window and the colors of the system', async ({ page }) => {
  await openCreator(page);
  await createGroup(page, randomUUID());
  const chat = messages(page);
  await say(chat, 'Who drives?');
  const message = messageWith(chat, 'Who drives?');
  const heart = (await messageTools(message)).getByRole('button', { name: 'Red heart' });
  await heart.click();
  await expect(reactions(message)).toHaveCount(1);
  const size = page.viewportSize()!;
  // Here the quick reactions would lie over the words, and the menu has them too.
  await page.setViewportSize({ width: 500, height: 700 });
  await expect((await messageTools(message)).getByRole('button', { name: 'Reply' })).toBeVisible();
  await expect(heart).toBeHidden();

  // A small window at twice the size, and a text that would need all of it.
  await page.setViewportSize({ width: 640, height: 400 });
  await composer(chat).fill('One\nTwo\nThree\nFour\nFive');
  await chat.getByRole('button', { name: 'Add an emoji' }).click();
  const list = page.getByRole('dialog', { name: 'Emoji' }).locator('.ui-picker__list');
  await expect.poll(async () => (await list.boundingBox())!.height).toBeGreaterThan(150);
  await expect(sendButton(chat)).toBeInViewport({ ratio: 1 });
  await page.keyboard.press('Escape');

  await page.setViewportSize(size);
  await page.emulateMedia({ forcedColors: 'active' });
  await (await messageTools(message)).getByRole('button', { name: 'More actions' }).click();
  /** Without the opacity. What draws nothing has the color of the system too. */
  const color = (name: string) => page.getByRole('menuitemcheckbox', { name }).evaluate(node => getComputedStyle(node).backgroundColor.match(/\d+/g)!.slice(0, 3));
  expect(await color('Red heart')).not.toEqual(await color('Thumbs up'));
  // The focus is to be seen on one that is yours.
  await page.keyboard.press('Escape');
  const line = () => reactions(message).evaluate(node => getComputedStyle(node).outlineColor);
  const yours = await line();
  await reactions(message).focus();
  expect(await line()).not.toBe(yours);
});

test('channel history survives offline delivery and live access removal closes chat', async ({ page, browser, baseURL }) => {
  test.setTimeout(60_000);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const link = await invite(page, name);
  const friend = await browser.newPage({ baseURL });
  try {
    await start(friend, 'Mara');
    await joinGroup(friend, link);
    await friend.goto('about:blank');
    // Drop a real committed acknowledgement, then let the retry reach
    // the same server. Leave the authentication and roster frames intact.
    let interrupted = false;
    await friend.routeWebSocket('**/api/v1/groups*', socket => {
      const server = socket.connectToServer();
      server.onMessage(async data => {
        const frame = typeof data === 'string'
          ? JSON.parse(data) as { result?: { reply?: { ack?: string } } }
          : undefined;
        if (!interrupted && frame?.result?.reply?.ack) {
          interrupted = true;
          await socket.close();
          return;
        }
        socket.send(data);
      });
    });
    // Nothing counts as read in a window that is not in front.
    await friend.addInitScript(() => {
      Object.defineProperty(document, 'hasFocus', { configurable: true, value: () => false });
    });
    const sender = messages(page);
    const text = '<b>Game night?</b> ' + randomUUID();
    await say(sender, text);
    await expect(messageWith(sender, text)).toHaveCount(1);
    await expect(sender.getByText(text, { exact: true })).toHaveCount(1);
    await expect(composer(sender)).toHaveValue('');
    await friend.goto('/groups');
    const recipient = messages(friend);
    const badge = sidebar(friend, name).getByText('1 unread', { exact: true });
    await expect(badge).toBeAttached();
    const invitation = messageWith(recipient, text);
    await expect(invitation).toBeVisible();
    await expect(recipient.getByRole('separator', { name: 'New messages' })).toBeVisible();
    await expect(badge).toBeAttached();
    await conversationMenu(recipient, 'Mark as read');
    await expect(badge).toHaveCount(0);
    await expect(recipient.getByRole('separator', { name: 'New messages' })).toHaveCount(0);
    // Each person can have several reactions to a message.
    const chips = reactions(invitation);
    await react(invitation, 'Thumbs up');
    await expect(chips).toHaveAccessibleName('Thumbs up, 1: you');
    await expect(chips).toHaveAttribute('aria-pressed', 'true');
    await react(invitation, 'Rocket');
    await expect(chips.nth(1)).toHaveAccessibleName('Rocket, 1: you');
    await chips.first().click();
    // It goes once the server has taken it back.
    await expect(chips).toHaveCount(1);
    await expect(chips).toHaveAccessibleName('Rocket, 1: you');
    const original = messageWith(sender, text);
    await expect(original.getByRole('button', { name: 'Rocket, 1: Mara', exact: true })).toBeVisible({ timeout: 12_000 });
    await expect(reactions(original)).toHaveCount(1, { timeout: 12_000 });
    const response = 'See you there ' + randomUUID();
    const reply = async () => (await messageTools(invitation)).getByRole('button', { name: 'Reply', exact: true }).click();
    await reply();
    await expect(composer(recipient)).toBeFocused();
    await composer(recipient).fill(response);
    await recipient.getByRole('button', { name: 'Cancel reply' }).click();
    await expect(composer(recipient)).toHaveValue(response);
    await reply();
    await sendButton(recipient).click();
    // The answer to this message got lost with the connection, so nobody here
    // knows whether it arrived. Another try does not post it twice.
    await expect(recipient.getByRole('alert').getByText(/^Not sent\. The connection was lost\./)).toBeVisible();
    expect(interrupted).toBe(true);
    await expect(composer(recipient)).toHaveValue('');
    // The connection comes back by itself. Until then, a try only says so.
    await expect(async () => {
      await recipient.getByRole('button', { name: 'Try again' }).click({ timeout: 1000 });
      await expect(recipient.getByRole('alert')).toHaveCount(0, { timeout: 1000 });
    }).toPass({ timeout: 15_000 });
    await expect(messageWith(recipient, response)).toBeVisible();
    await expect(recipient.getByText(response)).toHaveCount(1);
    await expect(messageWith(sender, response)).toBeVisible({ timeout: 12_000 });
    await expect(sender.locator('.message__quote')).toContainText(text);
    await expect(recipient.locator('.message__quote')).toContainText(text);
    const amended = 'Updated time ' + randomUUID();
    const draft = composer(sender);
    await draft.fill('still writing');
    await messageMenu(messageWith(sender, text), 'Edit');
    await sender.getByRole('textbox', { name: 'Edit message' }).fill(amended);
    await sender.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(messageWith(sender, amended)).toBeVisible();
    const updated = messageWith(recipient, amended);
    await expect(updated).toBeVisible({ timeout: 12_000 });
    await expect(recipient.getByText(text)).toHaveCount(0);
    await expect(recipient.locator('.message__quote')).toHaveText('Reply to The original message is gone');
    // What people said about it stays.
    await expect(reactions(updated)).toHaveAccessibleName('Rocket, 1: you');
    await recipient.getByRole('button', { name: 'Search messages' }).click();
    const search = recipient.getByRole('searchbox', { name: 'Search messages' });
    await search.fill('updated TIME');
    await search.press('Enter');
    await expect(messageWith(recipient, response)).toHaveCount(0);
    await expect(updated).toBeVisible();
    // A message of someone else can be answered here, but not changed.
    await (await messageTools(updated)).getByRole('button', { name: 'More actions', exact: true }).click();
    const items = friend.getByRole('menuitem');
    await expect(items).toHaveText(['', 'Show in conversation', 'Reply', 'Copy text']);
    await expect(items.first()).toHaveAccessibleName('Add reaction');
    await friend.keyboard.press('Escape');
    await expect(badge).toHaveCount(0);
    await messageMenu(messageWith(sender, amended), 'Delete');
    await confirm(page, 'Delete message');
    await expect(sender.getByText(amended)).toHaveCount(0);
    await expect(draft).toHaveValue('still writing');
    await expect(recipient.getByText(amended)).toHaveCount(0, { timeout: 12_000 });
    await expect(recipient.getByRole('heading', { name: 'No messages match' })).toBeVisible();
    await recipient.getByRole('button', { name: 'Close search' }).click();
    await expect(messageWith(recipient, response)).toBeVisible();
    await ban(page, name, 'Mara');
    await expect(goneGroup(friend)).toBeVisible();
    await expect(recipient).toHaveCount(0);
    await expect(friend.getByText(response)).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('recover a membership on a fresh profile and retire the old primary', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const title = randomUUID();
  await createGroup(page, title);
  const invitation = await invite(page, title);
  const old = await browser.newPage({ baseURL });
  const fresh = await browser.newPage({ baseURL });
  try {
    for (const profile of [old, fresh]) await start(profile, 'Mara');
    await joinGroup(old, invitation);
    await expect(groupTile(old, title)).toBeVisible();
    await old.goto('/settings/recovery');
    await old.getByRole('button', { name: 'Make a new code' }).click();
    await confirm(old, 'Make new code');
    await expect(old.getByRole('button', { name: 'Copy recovery code' })).toBeVisible();
    const code = await old.getByRole('group', { name: 'Recovery code', exact: true }).locator('code').innerText();
    await fresh.goto('/settings/recovery');
    await expect(groupTile(fresh, title)).toHaveCount(0);
    await fresh.getByLabel('Recovery code you saved', { exact: true }).fill(code);
    await fresh.getByRole('button', { name: 'Recover', exact: true }).click();
    await confirm(fresh, 'Recover account');
    await expect(fresh.getByText(/You have the account back\./)).toBeVisible();
    await groupTile(fresh, title).click();
    await expect(messages(fresh)).toBeVisible();
    await fresh.reload();
    await expect(messages(fresh)).toBeVisible();
    await comeBack(old);
    await expect(groupTile(old, title)).toHaveCount(0);
    await expect(old.getByRole('alert')).toBeVisible();
  } finally {
    await old.close();
    await fresh.close();
  }
});

async function verifyReleaseAssets(page: Page, origin: URL) {
  const outside = new Set<string>();
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin === origin.origin) return route.continue();
    outside.add(url.origin);
    return route.abort();
  });
  await page.goto('/welcome');
  await expect(page.locator('main h1').first()).toBeVisible();
  // Preconnect hints and CSP-blocked links need not emit a request.
  expect(await page.locator('head link[href]').evaluateAll(links =>
    links.map(link => new URL((link as HTMLLinkElement).href).origin)
      .filter(value => value !== location.origin))).toEqual([]);
  const loaded = await page.evaluate(async () => {
    const faces = await Promise.all(['400 16px "Space Grotesk"', '400 16px "IBM Plex Mono"', '500 16px "IBM Plex Mono"']
      .map(font => document.fonts.load(font)));
    return faces.every(list => list.length > 0 && list.every(face => face.status === 'loaded'));
  });
  expect([...outside]).toEqual([]);
  expect(loaded).toBe(true);
  await page.unroute('**/*');

  const index = await readFile('dist/index.html');
  for (const path of ['/', '/groups', '/friends', '/join', '/link', '/settings', '/settings/devices', '/welcome', '/onboarding', '/present/demo', '/r/demo']) {
    const response = await page.request.get(path, { maxRedirects: 0 });
    expect(response.status(), path).toBe(200);
    expect((await response.body()).equals(index), path).toBe(true);
  }
  for (const entry of await readdir('dist/assets', { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const file = resolve(entry.parentPath, entry.name);
    const path = file.slice(resolve('dist').length).replaceAll('\\', '/');
    const response = await page.request.get(path, { maxRedirects: 0 });
    expect(response.status(), path).toBe(200);
    expect((await response.body()).equals(await readFile(file)), path).toBe(true);
  }
}

test('linked readers synchronize offline history across server restarts', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_GROUPS_RESTART !== '1', 'Owns a disposable release server');
  test.setTimeout(60_000);
  const origin = new URL(baseURL!);
  expect(origin.hostname).toBe('127.0.0.1');
  const probe = createServer();
  await once(probe.listen(Number(origin.port), origin.hostname), 'listening');
  const closed = once(probe, 'close');
  probe.close();
  await closed;
  const primary = await browser.newPage({ baseURL });
  const linked = await browser.newPage({ baseURL });
  const readers = [primary, linked];
  const name = randomUUID();
  const badge = (user: Page) => sidebar(user, name).getByText(/^\d+ unread$/u);
  const boundary = (user: Page) => messages(user).getByRole('separator', { name: 'New messages' });
  const root = await mkdtemp(resolve(tmpdir(), 'clarity-linked-'));
  const binary = resolve('../target/release', process.platform === 'win32' ? 'clarity-server.exe' : 'clarity-server');
  const launch = () => spawn(binary, [], {
    cwd: root, windowsHide: true, stdio: 'ignore',
    env: {
      ...process.env, APP_ENV: 'development', APP_BIND_ADDRESS: origin.host,
      PUBLIC_BASE_URL: origin.origin, ALLOWED_ORIGINS: origin.origin,
      GROUPS_DB_PATH: resolve(root, 'groups.db'), GROUPS_GIFS: 'off', METRICS_BIND_ADDRESS: '', VOICE_ADDRESS: '',
      GROUPS_CREATOR_KEY: Buffer.from((JSON.parse(process.env.CLARITY_TEST_GROUP_KEY!) as JsonWebKey).x!, 'base64url').toString('base64'),
    },
  });
  let child = launch();
  async function ready() {
    await once(child, 'spawn');
    await expect.poll(async () => {
      if (child.exitCode !== null) throw new Error('Test server exited');
      return fetch(new URL('/readyz', origin), { signal: AbortSignal.timeout(500) })
        .then(response => response.ok).catch(() => false);
    }).toBe(true);
    expect(child.exitCode).toBeNull();
  }
  async function stop() {
    if (!child.pid || child.exitCode !== null || child.signalCode !== null) return;
    const exited = once(child, 'exit');
    child.kill('SIGKILL');
    await exited;
  }
  async function restart() {
    await Promise.all([page, ...readers].map(user => user.goto('about:blank')));
    await stop();
    child = launch();
    await ready();
    await Promise.all(readers.map(user => user.goto('/groups')));
  }
  try {
    await ready();
    await verifyReleaseAssets(page, origin);
    await openCreator(page);
    await createGroup(page, name);
    const link = await invite(page, name);
    for (const user of readers) await start(user, 'Mara');
    await joinGroup(primary, link);
    await linked.goto('/settings/devices');
    const { sheet, code } = await showDeviceCode(primary);
    await useDeviceCode(linked, code);
    await expect(sheet.getByText(/ is linked\.$/)).toBeVisible();
    await groupTile(linked, name).click();
    await expect(messages(linked)).toBeVisible();
    for (const user of readers) {
      await user.goto('about:blank');
      await user.addInitScript(() => {
        Object.defineProperty(document, 'hasFocus', { value: () => false });
        Object.defineProperty(window, 'setInterval', { value: () => 0 });
      });
    }
    const posts = ['Game tonight?', 'Starting at eight'];
    async function verifyHistory(user: Page) {
      for (const text of posts) await expect(messageWith(messages(user), text)).toBeVisible();
      await expect(messages(user)).toContainText(/Game tonight\?[\s\S]*Starting at eight/u);
    }
    for (const text of posts) {
      await say(messages(page), text);
      await expect(messageWith(messages(page), text)).toBeVisible();
    }
    await restart();
    for (const user of readers) {
      await expect(badge(user)).toHaveText('2 unread');
      await verifyHistory(user);
      await expect(boundary(user)).toBeVisible();
    }
    const draft = composer(messages(primary));
    await draft.fill('Still typing');
    await conversationMenu(messages(linked), 'Mark as read');
    for (const user of readers) {
      await expect(badge(user)).toHaveCount(0);
      await expect(boundary(user)).toHaveCount(0);
    }
    await expect(draft).toHaveValue('Still typing');
    await restart();
    for (const user of readers) {
      await verifyHistory(user);
      await expect(badge(user)).toHaveCount(0);
      await expect(boundary(user)).toHaveCount(0);
    }
  } finally {
    await stop();
    await Promise.all(readers.map(user => user.close()));
    await rm(root, { recursive: true, force: true });
  }
});

test('link a second signing key, reconnect and revoke it', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const title = randomUUID();
  await createGroup(page, title);
  const other = await browser.newPage({ baseURL });
  try {
    await start(other, 'Laptop');
    await other.goto('/settings/devices');
    const { sheet, code } = await showDeviceCode(page);
    await expect(page.getByRole('button', { name: /^Remove / })).toHaveCount(0);
    // It works for whoever types it by hand.
    await useDeviceCode(other, ' ' + code.toLowerCase().replace('-', ' '));
    // The device that showed the code notices by itself.
    await expect(sheet.getByText(/ is linked\.$/)).toBeVisible();
    await sheet.getByRole('button', { name: 'Done', exact: true }).click();
    const remove = page.getByRole('button', { name: /^Remove / });
    await expect(remove).toHaveCount(1);
    const group = groupTile(other, title);
    await expect(group).toBeVisible();
    await other.getByRole('button', { name: 'Use this device’s own groups' }).click();
    await expect(group).toHaveCount(0);
    await other.keyboard.press('Control+k');
    await other.getByRole('combobox', { name: 'Search' }).fill(title);
    await expect(other.getByText('Nothing matches', { exact: true })).toBeVisible();
    await other.keyboard.press('Escape');
    // Its own groups were a step away, and the others are a code away.
    const next = await showDeviceCode(page);
    expect(next.code).not.toBe(code);
    await useDeviceCode(other, next.code);
    await closeDialog(next.sheet);
    await group.click();
    await expect(messages(other)).toBeVisible();
    await other.reload();
    await expect(messages(other)).toBeVisible();
    await expect(group).toBeVisible();
    await remove.click();
    await confirm(page, 'Remove device');
    await expect(remove).toHaveCount(0);
    await comeBack(other);
    await expect(group).toHaveCount(0);
    await other.reload();
    await expect(other.getByRole('alert')).toBeVisible();
    await expect(group).toHaveCount(0);
  } finally {
    await other.close();
  }
});

/** Only the isolated --routing fixture enables the private scrape listener.
 * Compare routing intent with the separate WebRTC byte assertions. */
async function expectVoiceRoutes(expected: Record<string, number>) {
  if (process.env.METRICS_BIND_ADDRESS !== '127.0.0.1:3189') return;
  await expect.poll(async () => {
    const response = await fetch('http://127.0.0.1:3189/metrics', { signal: AbortSignal.timeout(2000) });
    expect(response.ok).toBe(true);
    const counts: Record<string, number> = {};
    for (const line of (await response.text()).split('\n')) {
      const match = /^clarity_group_voice_([a-z_]+) (\d+)$/u.exec(line);
      if (match?.[1]) counts[match[1]] = Number(match[2]);
    }
    return counts;
  }).toMatchObject(expected);
}

async function chooseServerForCall(page: Page) {
  const panel = await audioSettings(page);
  const choice = panel.getByRole('switch', { name: 'Use the server for this call' });
  if (!await choice.isChecked()) await choice.click();
  await expect(choice).toBeChecked();
  await closeDialog(panel);
}

test('private voice routes nothing to an older server until the caller opts in', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  await observeVoice(page);
  await withoutPeerTicket(page, false);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await channelRow(page, name, 'Lounge').click();
  const alert = page.getByRole('alert').filter({ hasText: 'This server needs forwarding' });
  await expect(alert).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { peers: RTCPeerConnection[] }).peers.length)).toBe(0);
  expect(await liveMics(page)).toBe(0);
  await page.evaluate(() => sessionStorage.setItem('clarity:test:force-relay', 'enabled'));
  await page.getByRole('button', { name: 'Try again', exact: true }).click();
  await expect(inCall(page)).toBeVisible({ timeout: 15_000 });
  await muted(page);
  await leaveCall(page);
});

for (const mode of [
  'current clients', 'older viewer', 'older server',
  'screen-only viewer', 'screen-only publisher', 'screen-only server',
] as const) {
  test('private voice routes a screen only while watched (' + mode + ')', async ({ page, browser, baseURL }) => {
    test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
    test.setTimeout(90_000);
    const friend = await browser.newPage({ baseURL });
    try {
      await observeVoice(page);
      // The previous grant provided screen signaling but no peer routing.
      const oldPublisher = mode === 'older server' || mode === 'screen-only server' || mode === 'screen-only publisher';
      if (oldPublisher) await withoutPeerTicket(page, true, mode.startsWith('screen-only'));
      if (mode !== 'current clients' && mode !== 'screen-only publisher') {
        await withoutPeerTicket(friend, true, mode.startsWith('screen-only'));
      }
      await openCreator(page);
      const name = randomUUID();
      await createGroup(page, name);
      const inviteLink = await invite(page, name);
      await joinCall(page, name);
      if (!oldPublisher) await chooseServerForCall(page);
      await installDisplay(page, 'red');
      await share(page, { sound: true });
      await expect.poll(() => liveDisplayTracks(page)).toBe(2);
      const silent = { video: 0, audio: 0, senders: 0 };
      expect(await screenUpload(page)).toEqual(silent);
      await start(friend, 'Mara');
      await joinGroup(friend, inviteLink);
      await joinCall(friend, name);
      if (mode === 'screen-only publisher') await chooseServerForCall(friend);
      await expect(watchButtons(friend)).toHaveCount(1, { timeout: 12_000 });
      // Wait across several synthetic frames and audio packets.
      await page.waitForTimeout(800);
      expect(await screenUpload(page)).toEqual(silent);
      // Replacing an idle source must not let the SDK reattach a sender.
      await changeShare(page, { sound: true });
      await expect.poll(() => page.evaluate(() => (window as unknown as DisplayWindow).displays
        .map(track => track.readyState))).toEqual(['ended', 'ended', 'live', 'live']);
      await expect(watchButtons(friend)).toHaveCount(1);
      await page.waitForTimeout(800);
      expect(await screenUpload(page)).toEqual(silent);
      for (const end of ['stop', 'leave']) {
        const account = await watchNewShare(friend);
        await expect(watchedScreen(friend, account)).toBeVisible();
        // Show whether the publisher attached both tracks if the RTP check times out.
        await expect.poll(async () => ({
          ...await mediaPaths(page),
          senders: (await screenUpload(page)).senders,
        }), {
          timeout: 12_000, message: 'Expected new picture and sound bytes on the ' + (end === 'stop' ? 'first watch' : 'rewatch'),
        }).toEqual({ direct: [], server: ['audio', 'video'], senders: 2 });
        await decodedScreen(friend, account, 2);
        await expect.poll(async () => (await screenUpload(page)).audio).toBeGreaterThan(0);
        expect((await screenUpload(page)).video).toBeGreaterThan(0);
        if (end === 'stop') await (await screenTool(friend, account, 'Stop watching')).click();
        else await leaveCall(friend);
        await expect.poll(async () => (await screenUpload(page)).senders, { timeout: 10_000 }).toBe(0);
        const stopped = await screenUpload(page);
        await page.waitForTimeout(800);
        const later = await screenUpload(page);
        expect(later.video).toBeLessThanOrEqual(stopped.video);
        expect(later.audio).toBeLessThanOrEqual(stopped.audio);
        expect(later.senders).toBe(0);
        expect(await liveDisplayTracks(page)).toBe(2);
      }
      await stopShare(page);
      await expect.poll(() => liveDisplayTracks(page)).toBe(0);
    } finally {
      await friend.close();
    }
  });
}

test('private voice shares one upload until the last current or older viewer stops', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(90_000);
  const current = await browser.newPage({ baseURL });
  const older = await browser.newPage({ baseURL });
  try {
    await observeVoice(page);
    await withoutPeerTicket(older);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    for (const [viewer, alias] of [[current, 'Leo'], [older, 'Mara']] as const) {
      const invitation = await invite(page, name);
      await start(viewer, alias);
      await joinGroup(viewer, invitation);
      await joinCall(viewer, name);
    }
    await joinCall(page, name);
    await chooseServerForCall(page);
    await installDisplay(page, 'red');
    await share(page, { sound: true });
    const a = await watchNewShare(older);
    const b = await watchNewShare(current);
    const watching = async (color: 0 | 2) => {
      await Promise.all([decodedScreen(older, a, color), decodedScreen(current, b, color)]);
      await expect.poll(async () => (await screenUpload(page)).senders).toBe(2);
    };
    await watching(0);
    await pauseShare(page);
    await expect.poll(async () => (await screenUpload(page)).senders).toBe(0);
    await resumeShare(page);
    await watching(0);
    await changeShare(page, { sound: true });
    await watching(2);
    await (await screenTool(older, a, 'Stop watching')).click();
    await decodedScreen(current, b, 2);
    expect((await screenUpload(page)).senders).toBe(2);
    await leaveCall(current);
    await expect.poll(async () => (await screenUpload(page)).senders).toBe(0);
    expect(await liveDisplayTracks(page)).toBe(2);
    await stopShare(page);
  } finally {
    await Promise.all([current.close(), older.close()]);
  }
});

test('private voice routes only requested media through LiveKit and returns to peers', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(90_000);
  const friend = await browser.newPage({ baseURL });
  try {
    await Promise.all([observeVoice(page), observeVoice(friend)]);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    const invitation = await invite(page, name);
    await start(friend, 'Mara');
    await joinGroup(friend, invitation);
    await joinCall(page, name);
    await joinCall(friend, name);
    for (const user of [page, friend]) {
      await expect(inCall(user)).toBeVisible({ timeout: 12_000 });
      await unmute(user);
    }
    for (const user of [page, friend]) {
      await expect.poll(() => receivedEnergy(user), { timeout: 12_000 }).toBeGreaterThan(0);
      await expect.poll(() => mediaPaths(user)).toEqual({ direct: ['audio'], server: [] });
    }
    await installDisplay(page, 'red');
    await share(page, { sound: true });
    await expect(watchButtons(friend)).toHaveCount(1);
    expect(await mediaPaths(page)).toEqual({ direct: ['audio'], server: [] });
    await expectVoiceRoutes({ peer_microphone_links: 2, peer_screen_links: 0,
      sfu_microphone_sources: 0, sfu_screen_sources: 0, requested_links: 0, capacity_links: 0 });
    const account = await watchNewShare(friend);
    await decodedScreen(friend, account, 0);
    await expect.poll(() => mediaPaths(page)).toEqual({ direct: ['audio', 'video'], server: [] });
    for (const enabled of [true, false]) {
      const panel = await audioSettings(friend);
      const choice = panel.getByRole('switch', { name: 'Use the server for this call' });
      await expect(choice).toBeChecked({ checked: !enabled });
      await choice.click();
      await expect(choice).toBeChecked({ checked: enabled });
      await closeDialog(panel);
      const paths = enabled ? { direct: [], server: ['audio', 'video'] } : { direct: ['audio', 'video'], server: [] };
      await expect.poll(() => mediaPaths(page), { timeout: 15_000 }).toEqual(paths);
      await expectVoiceRoutes(enabled
        ? { requested_links: 3, capacity_links: 0, sfu_microphone_sources: 2, sfu_screen_sources: 1 }
        : { requested_links: 0, capacity_links: 0, peer_microphone_links: 2, peer_screen_links: 1 });
      await decodedScreen(friend, account, 0);
      for (const user of [page, friend]) {
        const energy = await receivedEnergy(user);
        await expect.poll(() => receivedEnergy(user), { timeout: 12_000 }).toBeGreaterThan(energy);
      }
    }
    await pauseShare(page);
    await expect.poll(() => mediaPaths(page)).toEqual({ direct: ['audio'], server: [] });
    await resumeShare(page);
    await decodedScreen(friend, account, 0);
    await stopShare(page);
    await expect.poll(() => mediaPaths(page)).toEqual({ direct: ['audio'], server: [] });
    await expect.poll(() => liveDisplayTracks(page)).toBe(0);
  } finally {
    await friend.close();
  }
});

test('private voice reacts to packet loss on two outgoing microphone connections', async ({ page, browser, baseURL, browserName }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1' || browserName !== 'chromium', 'Requires the isolated Chromium voice lab');
  test.setTimeout(75_000);
  const one = await browser.newPage({ baseURL });
  const two = await browser.newPage({ baseURL });
  const control = await packetShaper(page);
  try {
    await Promise.all([observeVoice(page), observeVoice(one), observeVoice(two)]);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    for (const [user, alias] of [[one, 'Mara'], [two, 'Leo']] as const) {
      const invitation = await invite(page, name);
      await start(user, alias);
      await joinGroup(user, invitation);
      await joinCall(user, name);
    }
    await control.loss(12);
    await joinCall(page, name);
    await unmute(page);
    const listeners = async () => Promise.all([mediaPaths(one, 'inbound'), mediaPaths(two, 'inbound')]);
    const direct = { direct: ['audio'], server: [] };
    const forwarded = { direct: [], server: ['audio'] };
    await expect.poll(listeners, { timeout: 12_000 }).toEqual([direct, direct]);
    await expect.poll(() => sendingCopies(page, 'audio')).toBe(2);
    // Check real loss at both listeners. Leave the sender reports intact.
    await expect.poll(async () => Math.min(await receivedLoss(one, 'audio'), await receivedLoss(two, 'audio')),
      { timeout: 8000 }).toBeGreaterThan(0);
    await expect.poll(() => mediaPaths(page), { timeout: 42_000 }).toEqual(forwarded);
    await control.loss(0);
    await expect.poll(listeners, { timeout: 12_000 }).toEqual([forwarded, forwarded]);
    await expect.poll(() => sendingCopies(page, 'audio')).toBe(1);
    await expectVoiceRoutes({ capacity_links: 2, requested_links: 0, peer_microphone_links: 0, sfu_microphone_sources: 1 });
    await leaveCall(two);
    await expect.poll(() => mediaPaths(one, 'inbound'), { timeout: 12_000 }).toEqual(direct);
  } finally {
    await control.detach();
    await Promise.all([one.close(), two.close()]);
  }
});

test('private voice shares one screen upload after sustained pressure on two direct sends', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(90_000);
  const one = await browser.newPage({ baseURL });
  const two = await browser.newPage({ baseURL });
  try {
    await Promise.all([observeVoice(page), observeVoice(one), observeVoice(two)]);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    for (const [viewer, alias] of [[one, 'Mara'], [two, 'Leo']] as const) {
      const invitation = await invite(page, name);
      await start(viewer, alias);
      await joinGroup(viewer, invitation);
      await joinCall(viewer, name);
    }
    await joinCall(page, name);
    await unmute(page);
    await installDisplay(page, 'red');
    await share(page, { sound: false });
    const first = await watchNewShare(one);
    const second = await watchNewShare(two);
    await Promise.all([decodedScreen(one, first, 0), decodedScreen(two, second, 0)]);
    // Stay on real, healthy browser reports for longer than the initial
    // baseline and the three pressure intervals. A crowd alone is no opt-in.
    await page.waitForTimeout(10_000);
    expect(await mediaPaths(page)).toEqual({ direct: ['audio', 'video'], server: [] });
    // Vary only the bandwidth evidence. Actual capture, ICE, the two direct
    // senders, signaling, LiveKit, the handoff and subsequent playback are real.
    const senders = await page.evaluate(() => {
      const direct = (window as unknown as { peers: RTCPeerConnection[] }).peers.filter(pc =>
        pc.connectionState === 'connected' && pc.getSenders().some(s => s.track?.kind === 'video'));
      for (const pc of direct) {
        const read = pc.getStats.bind(pc);
        pc.getStats = async () => {
          const stats = new Map<string, { type: string; kind?: string; qualityLimitationReason?: string }>(await read());
          for (const [id, row] of stats) {
            if (row.type === 'outbound-rtp' && row.kind === 'video') {
              stats.set(id, { ...row, qualityLimitationReason: 'bandwidth' });
            }
          }
          return stats;
        };
      }
      return direct.length;
    });
    expect(senders).toBe(2);
    await expect.poll(() => mediaPaths(page), { timeout: 25_000 }).toEqual({ direct: ['audio'], server: ['video'] });
    await expect.poll(() => sendingCopies(page, 'video')).toBe(1);
    await expectVoiceRoutes({ capacity_links: 2, requested_links: 0, peer_microphone_links: 2, sfu_screen_sources: 1 });
    await Promise.all([decodedScreen(one, first, 0), decodedScreen(two, second, 0)]);
    const panel = await audioSettings(page);
    await expect(panel.getByText(/helping with limited upload/)).toBeVisible();
    await closeDialog(panel);
    await leaveCall(two);
    await expect.poll(() => mediaPaths(page), { timeout: 12_000 }).toEqual({ direct: ['audio', 'video'], server: [] });
    await decodedScreen(one, first, 0);
    await stopShare(page);
  } finally {
    await one.close();
    await two.close();
  }
});

test('private voice shares a microphone only for constrained listeners and keeps a healthy peer direct', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(90_000);
  const listeners = await Promise.all(['Mara', 'Leo', 'Ada'].map(async alias => ({ alias, user: await browser.newPage({ baseURL }) })));
  try {
    await Promise.all([page, ...listeners.map(l => l.user)].map(user => observeVoice(user)));
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    for (const { alias, user } of listeners) {
      const invitation = await invite(page, name);
      await start(user, alias);
      await joinGroup(user, invitation);
      await joinCall(user, name);
    }
    await joinCall(page, name);
    await unmute(page);
    const paths = async () => Promise.all(listeners.map(({ user }) => mediaPaths(user, 'inbound')));
    const direct = { direct: ['audio'], server: [] };
    const forwarded = { direct: [], server: ['audio'] };
    await expect.poll(paths, { timeout: 15_000 }).toEqual([direct, direct, direct]);
    // Change only the loss in the sender's RTCP observations for two links.
    // Every path assertion measures live RTP on a real receiver.
    const count = await page.evaluate(() => {
      const senders = (window as unknown as { peers: RTCPeerConnection[] }).peers.filter(pc =>
        pc.connectionState === 'connected' && pc.getSenders().some(s => s.track?.kind === 'audio'));
      for (const pc of senders.slice(0, 2)) {
        const read = pc.getStats.bind(pc);
        pc.getStats = async () => {
          type Row = {
            type: string; kind?: string; localId?: string; packetsSent?: number; reportsReceived?: number; packetsLost?: number; fractionLost?: number;
          };
          const stats = new Map<string, Row>(await read());
          for (const [id, row] of stats) {
            if (row.type !== 'outbound-rtp' || row.kind !== 'audio' || !row.packetsSent) continue;
            const prior = [...stats].find(([, r]) => r.type === 'remote-inbound-rtp' && r.localId === id);
            stats.set(prior?.[0] ?? 'feedback', { ...prior?.[1], type: 'remote-inbound-rtp', localId: id,
              reportsReceived: row.packetsSent, packetsLost: Math.floor(row.packetsSent / 10), fractionLost: 0.1 });
          }
          return stats;
        };
      }
      return senders.length;
    });
    expect(count).toBe(3);
    await expect.poll(() => mediaPaths(page), { timeout: 25_000 }).toEqual({ direct: ['audio'], server: ['audio'] });
    await expect.poll(() => sendingCopies(page, 'audio')).toBe(2);
    await expect.poll(paths, { timeout: 15_000 }).toEqual(expect.arrayContaining([direct, forwarded]));
    await expectVoiceRoutes({ capacity_links: 2, requested_links: 0, peer_microphone_links: 1, sfu_microphone_sources: 1 });
    const received = await paths();
    expect(received.filter(p => p.server.length)).toEqual([forwarded, forwarded]);
    expect(received.filter(p => p.direct.length)).toEqual([direct]);
    await Promise.all(listeners.map(async ({ user }) => {
      const baseline = await receivedEnergy(user);
      await expect.poll(() => receivedEnergy(user)).toBeGreaterThan(baseline);
    }));
    await mic(page).click();
    await expect.poll(() => liveMics(page)).toBe(0);
    await expect.poll(() => mediaPaths(page)).toEqual({ direct: [], server: [] });
    await unmute(page);
    await expect.poll(paths, { timeout: 15_000 }).toEqual([direct, direct, direct]);
  } finally {
    await Promise.all(listeners.map(({ user }) => user.close()));
  }
});

test('private voice remembers a friend’s volume across groups and a reload without automatically joining', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(75_000);
  const friend = await browser.newPage({ baseURL });
  try {
    await observeVoice(page);
    await openCreator(page);
    await start(friend, 'Mara');
    const first = randomUUID();
    const second = randomUUID();
    for (const name of [first, second]) {
      await createGroup(page, name);
      await joinGroup(friend, await invite(page, name));
    }
    await addChannel(page, second, 'Studio', 'voice');
    await joinCall(page, second, 'Studio');
    await joinCall(friend, second, 'Studio');
    const sound = await soundOf(page, 'Mara');
    await expect(sound.volume).toHaveValue('100');
    await sound.volume.fill('35');
    await expect(sound.volume).toHaveValue('35');
    await sound.mute.click();
    await expect(sound.mute).toBeChecked();
    await expect(sound.volume).toHaveValue('35');
    await closePopups(page);
    await groupTile(page, first).click();
    await expect(messages(page, 'general')).toBeVisible();
    await groupTile(page, second).click();
    await expect(callView(page).getByRole('heading', { name: 'Studio', exact: true })).toBeVisible();
    await expect(inCall(page)).toBeVisible();
    for (const caller of [page, friend]) {
      await leaveCall(caller);
      await expect(callPanel(caller)).toHaveCount(0);
    }

    await page.reload();
    await groupTile(page, second).click();
    await expect(channelRow(page, second, 'Studio')).toHaveAttribute('aria-current', 'true');
    await expect(page.getByRole('button', { name: 'Join call', exact: true })).toBeVisible();
    await expect(callPanel(page)).toHaveCount(0);
    const { sinks } = await observeSinks(page);
    await joinCall(page, first);
    await joinCall(friend, first);
    await unmute(friend);
    const later = await soundOf(page, 'Mara');
    await expect(later.volume).toHaveValue('35');
    await expect(later.mute).not.toBeChecked();
    await closePopups(page);
    const playingVolume = () => sinks.evaluate(elements => {
      const playing = elements.filter(element => element.srcObject && !element.paused && !element.muted);
      return playing.length === 1 ? playing[0]?.volume : undefined;
    });
    await expect.poll(() => receivedEnergy(page), { timeout: 12_000 }).toBeGreaterThan(0);
    await expect.poll(() => mediaPaths(page, 'inbound')).toEqual({ direct: ['audio'], server: [] });
    await expect.poll(playingVolume).toBeCloseTo(0.35);

    // Switching routes replaces the microphone track in the same call.
    await chooseServerForCall(page);
    await expect.poll(() => mediaPaths(page, 'inbound'), { timeout: 15_000 }).toEqual({ direct: [], server: ['audio'] });
    await expect.poll(playingVolume).toBeCloseTo(0.35);

    // Looking at the other group's saved voice channel must not switch calls.
    await groupTile(page, second).click();
    await expect(page.getByRole('heading', { name: 'Studio', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Join call', exact: true })).toBeVisible();
    await expect(callPanel(page).getByRole('button', { name: 'Open the call in Lounge' })).toBeVisible();
    await expect(inCall(page)).toBeVisible();

    // The lab shares one creator with a limit of 16 memberships.
    await leaveCall(page);
    await expect(callPanel(page)).toHaveCount(0);
    for (const name of [first, second]) {
      await groupSettings(page, name, 'Overview');
      await page.getByRole('button', { name: 'Delete group', exact: true }).click();
      await confirm(page, 'Delete group');
      await expect(groupTile(page, name)).toHaveCount(0);
    }
  } finally {
    await friend.close();
  }
});

test('private voice carries audio and a ban stops capture', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(60_000);
  const response = await page.request.get('http://127.0.0.1:' + process.env.CLARITY_TEST_SERVER_PORT + '/groups');
  expect(response.headers()['permissions-policy']).toContain('microphone=(self)');
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const link = await invite(page, name);
  const friend = await browser.newPage({ baseURL });
  try {
    await observeVoice(friend);
    await start(friend, 'Mara');
    await joinGroup(friend, link, { hidden: true });
    const shareCall = friend.getByRole('switch', { name: 'Show which call I’m in' });
    const showCallToGroup = async (on: boolean) => {
      await groupSettings(friend, name, 'Overview');
      await expect(shareCall).toBeChecked({ checked: !on });
      await shareCall.click();
      await expect(shareCall).toBeChecked({ checked: on });
    };
    await groupSettings(friend, name, 'Overview');
    await friend.getByRole('switch', { name: /^Show me as online/ }).click();
    await expect(shareCall).toBeEnabled();
    await expect(shareCall).not.toBeChecked();
    await joinCall(friend, name);
    const calls = sidebar(page, name).getByRole('group', { name: 'Voice channels' });
    const listed = calls.getByText('Mara', { exact: true });
    await expect(calls.getByText('Muted', { exact: true })).toHaveCount(0);
    await comeBack(page);
    await groupSettings(page, name, 'Members');
    await expect(page.getByRole('main').getByText('Mara', { exact: true })).toBeVisible();
    await groupTile(page, name).click();
    await expect(listed).toHaveCount(0);
    await showCallToGroup(true);
    await expect(listed).toHaveCount(1);
    await leaveCall(friend);
    await expect(callPanel(friend)).toHaveCount(0);
    await expect(listed).toHaveCount(0);
    await joinCall(friend, name);
    await expect(listed).toHaveCount(1);
    await showCallToGroup(false);
    await expect(listed).toHaveCount(0);
    await joinCall(page, name);
    for (const user of [page, friend]) {
      await expect(inCall(user)).toBeVisible({ timeout: 12_000 });
      expect(await liveMics(user)).toBe(0);
    }
    // The friend opted out of group-wide listing but is visible to callers.
    const mutedPeople = people(page).getByText('Muted', { exact: true });
    await expect(mutedPeople).toHaveCount(2);
    await expect(channelRow(page, name, 'Lounge')).toHaveAttribute('aria-current', 'true');
    await expect(listed).toHaveCount(1);
    await expect(calls.getByText('Muted', { exact: true })).toHaveCount(2);
    await showCall(friend);
    const audio = await audioSettings(friend);
    await audio.getByRole('button', { name: 'Test microphone' }).click();
    await expect(audio.getByText('Say something. Nobody else hears it.')).toBeVisible();
    await expect.poll(() => audio.getByRole('meter', { name: 'Microphone level' }).getAttribute('aria-valuenow').then(Number)).toBeGreaterThan(0);
    expect(await receivedEnergy(page)).toBe(0);
    await audio.getByRole('button', { name: 'Stop test' }).click();
    await expect.poll(() => liveMics(friend)).toBe(0);
    await closeDialog(audio);
    await unmute(friend);
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
    await expect.poll(() => liveMics(friend)).toBe(1);
    await expect(mutedPeople).toHaveCount(1);
    await expect(callView(page).locator('.person-tile[data-speaking]')).toContainText('Mara', { timeout: 10_000 });
    await expect(calls.locator('.ui-avatar[data-speaking]')).toHaveCount(1, { timeout: 10_000 });
    // An active publisher must go dark for just the listener who muted them.
    const speaker = await soundOf(page, 'Mara');
    await speaker.mute.click();
    await expect(speaker.mute).toBeChecked();
    await expect(callView(page).locator('.person-tile[data-speaking]')).toHaveCount(0);
    await expect(calls.locator('.ui-avatar[data-speaking]')).toHaveCount(0);
    expect(await liveMics(friend)).toBe(1);
    await speaker.mute.click();
    await closePopups(page);
    await expect(callView(page).locator('.person-tile[data-speaking]')).toContainText('Mara', { timeout: 10_000 });
    await deafen(friend).click();
    await expect(people(friend).getByText('Deafened', { exact: true })).toHaveCount(1);
    await expect(mutedPeople).toHaveCount(2);
    await expect.poll(() => liveMics(friend)).toBe(0);
    await deafen(friend).click();
    await expect(deafen(friend)).toHaveAccessibleName('Deafen');
    await pushToTalk(friend, true);
    await friend.keyboard.down('v');
    await expect.poll(() => liveMics(friend)).toBe(1);
    await friend.evaluate(() => window.dispatchEvent(new Event('blur')));
    await expect.poll(() => liveMics(friend)).toBe(0);
    await friend.keyboard.up('v');
    await pushToTalk(friend, false);
    await unmute(friend);
    await expect.poll(() => liveMics(friend)).toBe(1);
    await ban(page, name, 'Mara');
    await groupSettings(page, name, 'Banned');
    await expect(page.getByRole('button', { name: 'Unban Mara' })).toBeVisible();
    await expect.poll(() => liveMics(friend)).toBe(0);
    await expect(inCall(friend)).toHaveCount(0);
    await expect(friend.getByRole('alert').filter({ hasText: 'you no longer have access' })).toBeVisible();
    await expect(groupTile(friend, name)).toHaveCount(0);
    await expect(inCall(page)).toBeVisible();
    await leaveCall(page);
    await expect(callPanel(page)).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('voice eviction outage retires the call and lets the owner rejoin muted', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_EVICTION_OUTAGE !== '1', 'Requires the isolated --eviction-outage lab');
  test.setTimeout(60_000);
  // Keep ListRooms and signaling healthy while removal fails.
  // Never record headers, tokens or messages.
  let attempts = 0;
  let rejectRemoval = false;
  const proxy = createServer((request, response) => {
    const removal = request.url === '/twirp/livekit.RoomService/RemoveParticipant';
    if (request.method === 'POST' &&
        (request.url === '/twirp/livekit.RoomService/ListRooms' || (removal && !rejectRemoval))) {
      const check = httpRequest({
        host: '127.0.0.1', port: 17880, method: 'POST', path: request.url, headers: request.headers,
      }, result => {
        response.writeHead(result.statusCode ?? 502, result.headers);
        result.pipe(response);
      });
      check.on('error', () => response.destroy());
      request.pipe(check);
      return;
    }
    if (removal) attempts++;
    request.resume();
    response.writeHead(503).end();
  });
  proxy.on('upgrade', (request, client, head) => {
    const upstream = connect(17880, '127.0.0.1');
    const close = () => { client.destroy(); upstream.destroy(); };
    client.on('error', close).on('close', close);
    upstream.on('error', close).on('close', close);
    upstream.write('GET ' + request.url + ' HTTP/1.1\r\n');
    for (let i = 0; i < request.rawHeaders.length; i += 2) {
      upstream.write(request.rawHeaders[i] + ': ' + request.rawHeaders[i + 1] + '\r\n');
    }
    upstream.write('\r\n');
    upstream.write(head);
    client.pipe(upstream).pipe(client);
  });
  const banned = await browser.newPage({ baseURL });
  const next = await browser.newPage({ baseURL });
  async function voiceMetrics() {
    const response = await fetch('http://127.0.0.1:3189/metrics', { signal: AbortSignal.timeout(2000) });
    expect(response.ok).toBe(true);
    const metrics = (await response.text()).split('\n');
    expect(metrics.includes('clarity_voice_control_up 1')).toBe(true);
    const name = 'clarity_group_voice_unconfirmed_evictions_total';
    expect(metrics.includes('# TYPE ' + name + ' counter')).toBe(true);
    const samples = metrics.filter(line => line.startsWith(name));
    expect(samples.length).toBe(1);
    expect(samples[0]?.startsWith(name + ' ')).toBe(true);
    return { failures: Number(samples[0]?.split(' ')[1]), idle: metrics.includes('clarity_group_voice_tasks 0') };
  }
  const name = randomUUID();
  async function join(user: Page, person: string) {
    await observeVoice(user);
    const link = await invite(page, name);
    await start(user, person);
    await joinGroup(user, link);
    await joinCall(user, name);
  }
  try {
    await once(proxy.listen(17881, '127.0.0.1'), 'listening');
    // Playwright retries share the server. Let it finish any removals from
    // the previous call before failing and counting this call's removals.
    let priorFailures = 0;
    if (test.info().retry) {
      await expect.poll(voiceMetrics, { timeout: 8000 }).toMatchObject({ idle: true });
      priorFailures = (await voiceMetrics()).failures;
    }
    rejectRemoval = true;
    await observeVoice(page);
    await observeSignaling(page);
    await openCreator(page);
    await createGroup(page, name);
    await joinCall(page, name);
    await join(banned, 'Mara');
    await unmute(page);
    await unmute(banned);
    for (const user of [page, banned]) {
      await expect.poll(() => receivedEnergy(user), { timeout: 10_000 }).toBeGreaterThan(0);
    }
    const remove = await askToBan(page, name, 'Mara');
    const before = await recoveryCounts(page);
    expect(attempts).toBe(0);
    expect(await voiceMetrics()).toEqual({ failures: priorFailures, idle: false });
    const start = performance.now();
    await remove();
    await expect(banned.getByRole('alert').filter({ hasText: 'you no longer have access' })).toBeVisible();
    await expect.poll(() => liveMics(banned)).toBe(0);
    const revoked = performance.now();
    await expect.poll(() => liveMics(page), { intervals: [25, 50, 100], timeout: 8000 }).toBe(0);
    const stopped = performance.now();
    expect(attempts).toBeGreaterThanOrEqual(3);
    await expect(inCall(page)).toBeVisible({ timeout: 20_000 });
    const after = await recoveryCounts(page);
    await expect.poll(voiceMetrics).toEqual({ failures: priorFailures + 2, idle: false });
    expect(attempts).toBe(6);
    expect(after.sockets).toBe(before.sockets);
    expect(after.peers).toBeGreaterThan(before.peers);
    expect(after.captures).toBe(before.captures);
    await join(next, 'Dan');
    await unmute(page);
    await expect.poll(() => receivedEnergy(next), { timeout: 10_000 }).toBeGreaterThan(0);
    await expect(inCall(banned)).toHaveCount(0);
    expect(await receivedEnergy(banned)).toBe(0);
    console.log('Failed eviction ms', { revoked: Math.round(revoked - start), stopped: Math.round(stopped - start) });
    rejectRemoval = false;
    for (const user of [page, next]) {
      await leaveCall(user);
      await expect(callPanel(user)).toHaveCount(0);
    }
    await expect.poll(voiceMetrics, { timeout: 8000 }).toEqual({ failures: priorFailures + 2, idle: true });
  } finally {
    proxy.close();
    proxy.closeAllConnections();
    await Promise.all([banned.close(), next.close()]);
  }
});

function startVoicePeer(tag: string, chat: boolean, nativePair = false) {
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const executable = tag ? 'voice_picker_peer' : 'voice_peer';
  const profile = process.env.CLARITY_VOICE_RELEASE === '1' ? 'release' : 'debug';
  const peer = spawn(resolve(process.env.CARGO_TARGET_DIR ?? '../target', profile, 'examples', executable + suffix), [], {
    windowsHide: true, env: { ...process.env, CLARITY_TEST_CHANNEL: chat ? '1' : undefined, CLARITY_PICKER_TAG: tag,
      CLARITY_TEST_NATIVE_PAIR: nativePair ? '1' : undefined },
  });
  let output = '';
  let failure: Error | undefined;
  peer.on('error', (error) => { failure = error; });
  peer.stdout.setEncoding('utf8').on('data', (text: string) => { output += text; });
  peer.stderr.setEncoding('utf8').on('data', (line: string) => {
    const reason = /reason[^"]*"([a-z ]+)"/u.exec(line)?.[1];
    if (reason) output += reason + '\n';
    const lab = /voice_lab.rs:(\d+):/u.exec(line);
    if (lab) failure = new Error('Native voice fixture failed on line ' + lab[1]);
    const at = /voice_picker_peer.rs:(\d+):/u.exec(line);
    if (at) failure = new Error('Windows picker fixture failed on line ' + at[1]);
  });
  const read = () => {
    if (failure) throw failure;
    if (peer.signalCode) throw new Error('Voice peer terminated by ' + peer.signalCode);
    if (peer.exitCode) throw new Error('Voice peer exited with code ' + peer.exitCode);
    return output;
  };
  const wait = async (event: string, from = 0) => {
    const current = () => read().slice(from);
    await expect.poll(() => current().includes(event) || current().includes('Ended') || current().includes('Sharing(Failed)'), { timeout: 18_000, message: 'Expected ' + event }).toBe(true);
    expect(current()).toContain(event);
  };
  const finish = async () => {
    // Tokio may be waiting for EOF on its blocking stdin reader. Let the
    // worker drop its runtime and drain media before accepting success.
    peer.stdin.end();
    await expect.poll(() => {
      read();
      return peer.exitCode;
    }, { timeout: 15_000, message: 'Native peer must exit cleanly after removal' }).toBe(0);
  };
  const close = () => {
    if (!peer.stdin.writableEnded) peer.stdin.end();
    if (peer.pid && peer.exitCode === null && peer.signalCode === null) peer.kill();
  };
  return { peer, read, wait, finish, close };
}

test('voice relay process restart releases both microphones until explicit unmute', async ({ page, browser, baseURL }) => {
  const config = process.env.CLARITY_RESTART_CONFIG;
  test.skip(!config, 'Requires the isolated --restart lab');
  test.setTimeout(100_000);
  const binary = resolve('../target/voice-lab', process.platform === 'win32' ? 'livekit-server.exe' : 'livekit-server');
  const startRelay = () => spawn(binary, ['--bind', '127.0.0.1'], {
    windowsHide: true, stdio: 'ignore', env: { ...process.env, LIVEKIT_CONFIG: config },
  });
  const other = process.env.CLARITY_VOICE_NATIVE === '1' ? undefined : await browser.newPage({ baseURL });
  const users = other ? [page, other] : [page];
  let native: ReturnType<typeof startVoicePeer> | undefined;
  let relay = startRelay();
  async function ready() {
    await once(relay, 'spawn');
    await expect.poll(async () => {
      if (relay.exitCode !== null) throw new Error('Disposable voice relay exited');
      return fetch('http://127.0.0.1:17880/', { signal: AbortSignal.timeout(500) })
        .then(response => response.ok).catch(() => false);
    }, { timeout: 12_000 }).toBe(true);
  }
  async function stop() {
    if (relay.exitCode !== null || relay.signalCode !== null) return;
    const exited = once(relay, 'exit');
    relay.kill('SIGKILL');
    await exited;
  }
  async function talk() {
    const mark = native?.read().length;
    for (const user of users) await unmute(user);
    if (native) {
      // Keep the native mic muted while verifying playback after rejoin.
      await native.wait('\nAudio\n', mark);
      expect(native.read().slice(mark)).not.toContain('Publishing');
      expect(await receivedEnergy(page)).toBe(0);
      native.peer.stdin.write('speak\n');
      await native.wait('Publishing', mark);
    }
    await Promise.all(users.map(async user => {
      const baseline = await receivedEnergy(user);
      await expect.poll(() => receivedEnergy(user), { timeout: 12_000 }).toBeGreaterThan(baseline + 0.0001);
      expect(await liveMics(user)).toBe(1);
    }));
  }
  try {
    await ready();
    for (const user of users) {
      await observeVoice(user);
      await observeSignaling(user);
    }
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    const link = await invite(page, name);
    if (other) {
      await start(other, 'Mara');
      await joinGroup(other, link);
    } else {
      native = startVoicePeer('', false);
      native.peer.stdin.write(codeOf(link) + '\n');
      await native.wait('Connected');
    }
    for (const user of users) await joinCall(user, name);
    await talk();
    const snapshots = await Promise.all(users.map(async user => ({ user, before: await recoveryCounts(user) })));
    const loss = native?.read().length;
    const cut = performance.now();
    await stop();
    await Promise.all(users.map(async user => {
      await expect.poll(() => liveMics(user), { timeout: 15_000 }).toBe(0);
      await expect(inCall(user)).toHaveCount(0);
    }));
    await native?.wait('Recovering', loss);
    const released = performance.now();
    // Keep the process down through the first 1.5 second recovery attempt.
    await new Promise(resolve => setTimeout(resolve, 3000));
    const restart = native?.read().length;
    relay = startRelay();
    await ready();
    await Promise.all(snapshots.map(async ({ user, before }) => {
      await expect(inCall(user)).toBeVisible({ timeout: 40_000 });
      const after = await recoveryCounts(user);
      expect(after.sockets).toBe(before.sockets);
      expect(after.peers).toBeGreaterThan(before.peers);
      expect(after.captures).toBe(before.captures);
      expect(await liveMics(user)).toBe(0);
      await muted(user);
    }));
    if (native) {
      await native.wait('Connected', restart);
      expect(native.read().slice(loss)).not.toContain('Publishing');
      expect(await receivedEnergy(page)).toBe(0);
    }
    const restored = performance.now();
    expect(restored - cut).toBeLessThan(60_000);
    await talk();
    console.log('Relay restart ms', { muted: Math.round(released - cut), rejoined: Math.round(restored - cut),
      unmuteAndAudio: Math.round(performance.now() - restored) });
  } finally {
    native?.close();
    await stop();
    await other?.close();
  }
});

test('voice reauthorizes after signaling loss, stays muted and lets the caller cancel retries', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(75_000);
  await observeVoice(page);
  await observeSignaling(page);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const link = await invite(page, name);
  const listener = await browser.newPage({ baseURL });
  const retry = callPanel(page).getByText('Reconnecting…', { exact: true });
  async function recover(mediaOnly: boolean | 'peers' = false) {
    const before = await dropSignaling(page, mediaOnly);
    await expect(retry).toBeVisible();
    await expect.poll(() => liveMics(page)).toBe(0);
    await expect(inCall(page)).toBeVisible({ timeout: 20_000 });
    const after = await recoveryCounts(page);
    if (mediaOnly) expect(after.sockets).toBe(before.sockets);
    else expect(after.sockets).toBeGreaterThan(before.sockets);
    expect(after.peers).toBeGreaterThan(before.peers);
    // Even a short-lived automatic microphone request would leave a new track.
    expect(after.captures).toBe(before.captures);
    expect(await liveMics(page)).toBe(0);
    await expect(inCall(listener)).toBeVisible();
  }
  try {
    await observeVoice(listener);
    await start(listener, 'Mara');
    await joinGroup(listener, link);
    for (const user of [listener, page]) await joinCall(user, name);
    await unmute(page);
    await expect.poll(() => receivedEnergy(listener)).toBeGreaterThan(0);
    await recover();
    const baseline = await receivedEnergy(listener);
    await unmute(page);
    await expect.poll(() => receivedEnergy(listener), { timeout: 10_000 }).toBeGreaterThan(baseline);
    await recover(true);
    await unmute(page);
    await expect.poll(() => receivedEnergy(listener), { timeout: 10_000 }).toBeGreaterThan(0);
    await recover('peers');
    await pushToTalk(page, true);
    await deafen(page).click();
    await recover();
    // Both choices are still there after the call came back.
    const audio = await audioSettings(page);
    const ptt = audio.getByRole('switch', { name: 'Push to talk' });
    await expect(ptt).toBeChecked();
    await closeDialog(audio);
    await expect(deafen(page)).toHaveAccessibleName('Undeafen');
    const hold = callPanel(page).getByRole('button', { name: 'Hold to talk' });
    await expect(hold).toBeDisabled();
    await deafen(page).click();
    await expect(hold).toBeEnabled();
    const cancelled = await dropSignaling(page);
    await expect(retry).toBeVisible();
    await leaveCall(page);
    await expect(callPanel(page)).toHaveCount(0);
    // Observe past the 1.5-second first redial to catch uncancelled timers.
    // The group comes back by itself, the call does not.
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 2300)));
    await expect.poll(async () => (await recoveryCounts(page)).sockets, { timeout: 12_000 }).toBeGreaterThan(cancelled.sockets);
    await groupTile(page, name).click();
    await channelRow(page, name, 'general').click();
    await say(messages(page), 'Back without a call');
    await expect(messageWith(messages(page), 'Back without a call')).toBeVisible({ timeout: 12_000 });
    expect(await recoveryCounts(page)).toMatchObject({ peers: cancelled.peers, captures: cancelled.captures });
    await expect(callPanel(page)).toHaveCount(0);
  } finally {
    await listener.close();
  }
});

for (const route of ['peer', 'server'] as const) {
  test('private voice forced relay rotates credentials in place and reauthorizes after redial (' + route + ')', async ({ page, browser, baseURL }) => {
    const transport = process.env.CLARITY_VOICE_RELAY;
    test.skip(!transport, 'Requires the isolated voice TURN lab');
    if (process.env.CLARITY_TEST_VOICE !== '1' || (transport !== 'udp' && transport !== 'tcp' && transport !== 'tls')) {
      throw new Error('Expected an isolated voice lab and UDP, TCP or TLS relay');
    }
    test.setTimeout(110_000);
    await observeVoice(page, transport);
    await observeSignaling(page);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    const link = await invite(page, name);
    const friend = await browser.newPage({ baseURL });
    const users = [page, friend];
    const sample = () => Promise.all([voicePath(page, transport), voicePath(friend, transport)]);
    const checkAudio = async () => {
      await expect.poll(async () => (await sample()).every(s => s.verified && s.sent > 0 && s.energy > 0),
        { timeout: 15_000, message: 'Each browser must send and decode audio over the requested relay' }).toBe(true);
      const before = await sample();
      await expect.poll(async () => (await sample()).every((s, i) => {
        const previous = before[i];
        return previous !== undefined && s.verified && s.sent > previous.sent && s.energy > previous.energy;
      }),
      { timeout: 10_000, message: 'Audio must continue in both directions' }).toBe(true);
      const expected = route === 'peer' ? { direct: ['audio'], server: [] } : { direct: [], server: ['audio'] };
      await Promise.all(users.map(user => expect.poll(() => mediaPaths(user)).toEqual(expected)));
      const paths = ({ ids, media }: typeof before[0]) => ({ ids, media });
      return [paths(before[0]), paths(before[1])] as const;
    };
    try {
      await observeVoice(friend, transport);
      await start(friend, 'Mara');
      await joinGroup(friend, link);
      for (const user of users) {
        await joinCall(user, name);
        if (user === page && route === 'server') await chooseServerForCall(user);
        await unmute(user);
      }
      const initial = await checkAudio();
      for (const user of users) {
        const audio = await audioSettings(user);
        await expect(audio.getByText('Connected through your server’s relay.')).toBeVisible({ timeout: 10_000 });
        await closeDialog(audio);
      }
      await expect.poll(async () => (await sample()).every(s => s.verified && s.renewed),
        { timeout: 35_000, message: 'All peer configurations must rotate past original TURN expiry' }).toBe(true);
      expect(await checkAudio()).toEqual(initial);
      const before = await dropSignaling(page);
      await expect(callPanel(page).getByText('Reconnecting…', { exact: true })).toBeVisible();
      await expect(inCall(page)).toBeVisible({ timeout: 20_000 });
      expect((await recoveryCounts(page)).sockets).toBeGreaterThan(before.sockets);
      expect(await liveMics(page)).toBe(0);
      await unmute(page);
      const [redial, listener] = await checkAudio();
      expect(redial.ids.every(index => index >= before.peers)).toBe(true);
      if (route === 'server') {
        expect(listener).toEqual(initial[1]);
      } else {
        // A new grant must replace both microphone connections. The listener
        // keeps its independent LiveKit presence connection throughout.
        const idle = (sample: typeof listener) => sample.ids.filter(id => !sample.media.includes(id));
        expect(idle(initial[1]).length).toBeGreaterThan(0);
        expect(idle(listener)).toEqual(idle(initial[1]));
        expect(initial[1].media).toHaveLength(2);
        expect(listener.media).toHaveLength(2);
        expect(listener.media.every(id => id > Math.max(...initial[1].ids))).toBe(true);
      }
    } finally {
      await friend.close();
    }
  });
}

const qualityLab = process.env.CLARITY_VOICE_QUALITY === '1';

type DisplayWindow = Window & { displays: MediaStreamTrack[]; displayFill?: string };

// Substitute only the OS picker. The encoder, SFU, subscriptions and decoders
// are real. A moving counter keeps frames flowing even on a static background.
async function installDisplay(user: Page, color: string) {
  await user.evaluate(({ background, detailed, pattern }) => {
    const w = window as unknown as DisplayWindow;
    w.displays = [];
    navigator.mediaDevices.getDisplayMedia = options => {
      const canvas = document.createElement('canvas');
      canvas.width = detailed ? 1920 : 640;
      canvas.height = detailed ? 1080 : 360;
      const motion = detailed && background === 'lime';
      const ctx = canvas.getContext('2d')!;
      const stream = canvas.captureStream(motion ? 30 : 10);
      const audio = options?.audio ? new AudioContext() : undefined;
      if (audio) {
        const sink = audio.createMediaStreamDestination();
        const tone = audio.createOscillator();
        tone.connect(sink);
        tone.start();
        stream.addTrack(sink.stream.getAudioTracks()[0]!);
      }
      const fill = w.displays.length ? 'blue' : background;
      w.displays.push(...stream.getTracks());
      let frame = 0;
      const timer = setInterval(() => {
        if (!stream.active) {
          clearInterval(timer);
          void audio?.close();
          return;
        }
        ctx.fillStyle = w.displayFill ?? fill;
        ctx.fillRect(0, 0, canvas.width, canvas.height);
        ctx.fillStyle = 'white';
        ctx.font = '32px sans-serif';
        ctx.fillText('Frame ' + frame++, 20, 60);
        if (detailed) {
          ctx.fillStyle = 'white';
          ctx.fillRect(32, 96, 320, 32);
          ctx.fillStyle = 'black';
          ctx.font = '14px monospace';
          ctx.fillText('let count = items.length + 17;', 42, 116);
          if (motion) {
            ctx.fillStyle = 'white';
            const x = (frame * 17) % 1728;
            ctx.fillRect(x, 280, 192, 512);
            if (pattern) {
              ctx.fillStyle = 'black';
              for (let i = 0; i < 192; i += 32) ctx.fillRect(x + i, 512, 16, 64);
            }
          }
        }
      }, motion ? 33 : 100);
      return Promise.resolve(stream);
    };
  }, { background: color, detailed: qualityLab, pattern: process.env.CLARITY_VOICE_LINK === '1' });
}

function liveDisplayTracks(user: Page) {
  return user.evaluate(() => (window as unknown as DisplayWindow).displays.filter(t => t.readyState === 'live').length);
}

async function decodedScreen(viewer: Page, account: string, channel: 0 | 1 | 2) {
  const video = viewer.locator('video[aria-label="Screen from ' + account + '"]');
  await expect(video).toBeVisible();
  await expect.poll(() => video.evaluate((element: HTMLVideoElement, index) => {
    if (element.readyState < 2 || element.paused) return 0;
    const ctx = document.createElement('canvas').getContext('2d')!;
    ctx.drawImage(element, 0, 0, 1, 1);
    return ctx.getImageData(0, 0, 1, 1).data[index];
  }, channel), { timeout: 15_000, message: 'Expected decoded screen color for ' + account }).toBeGreaterThan(180);
  const frames = () => video.evaluate((element: HTMLVideoElement) => element.getVideoPlaybackQuality().totalVideoFrames);
  await expect.poll(frames).toBeGreaterThan(await frames());
}

/** The line around what has the focus can be seen on all sides. */
async function expectRing(target: Locator) {
  const { x, y, width, height } = (await target.boundingBox())!;
  const picture = await target.page().screenshot({ clip: { x: x - 4, y: y - 4, width: width + 8, height: height + 8 } });
  const seen = await target.evaluate(async (element, picture) => {
    const image = await createImageBitmap(new Blob([Uint8Array.from(atob(picture), letter => letter.charCodeAt(0))]));
    const ctx = new OffscreenCanvas(image.width, image.height).getContext('2d')!;
    ctx.fillStyle = getComputedStyle(element).outlineColor;
    ctx.fillRect(0, 0, 1, 1);
    const color = ctx.getImageData(0, 0, 1, 1).data;
    ctx.drawImage(image, 0, 0);
    const { data } = ctx.getImageData(0, 0, image.width, image.height);
    let seen = 0;
    for (let at = 0; at < data.length; at += 4) if ([0, 1, 2].every(part => Math.abs(data[at + part]! - color[part]!) < 8)) seen++;
    return seen;
  }, picture.toString('base64'));
  // It is two pixels wide, and one of them can be mixed with what is beside it.
  expect(seen).toBeGreaterThan(2 * (width + height));
}

async function observeSinks(viewer: Page) {
  // Observe the actual HTML sinks before requesting display audio.
  const sinks = await viewer.evaluateHandle(() => {
    const elements: HTMLAudioElement[] = [];
    window.Audio = new Proxy(window.Audio, {
      construct(target, args) {
        const element = Reflect.construct(target, args) as HTMLAudioElement;
        elements.push(element);
        return element;
      },
    });
    return elements;
  });
  const measure = (hz: number) => sinks.evaluate(async (elements, frequency) => {
    const context = new AudioContext();
    try {
      const analysers = elements.flatMap(element => {
        if (element.muted || element.paused || !(element.srcObject instanceof MediaStream)) return [];
        const source = context.createMediaStreamSource(element.srcObject);
        const sides = context.createChannelSplitter(2);
        source.connect(sides);
        const [both, left, right] = [0, 1, 2].map(which => {
          const analyser = context.createAnalyser();
          analyser.smoothingTimeConstant = 0;
          if (which) sides.connect(analyser, which - 1);
          else source.connect(analyser);
          return analyser;
        });
        return [{ both: both!, left: left!, right: right! }];
      });
      await new Promise(resolve => setTimeout(resolve, 180));
      return analysers.map(({ both, left, right }) => {
        const level = (analyser: AnalyserNode) => {
          const bins = new Float32Array(analyser.frequencyBinCount);
          analyser.getFloatFrequencyData(bins);
          return (hz: number, away = 0) => bins[Math.round(hz * analyser.fftSize / context.sampleRate) + away]!;
        };
        const all = level(both);
        return {
          excluded: all(1520), peak: all(frequency), side: Math.max(all(frequency, -5), all(frequency, 5)),
          left: level(left)(frequency), right: level(right)(frequency),
        };
      });
    } finally {
      await context.close();
    }
  }, hz);
  const tone = async (hz: number) => (await measure(hz)).some(({ peak }) => peak > -32);
  // The native mic passes through echo and noise suppression and automatic
  // gain. Check for a distinct 440 Hz peak above the surrounding spectrum.
  const expectMic = () => expect.poll(async () => {
    const levels = await measure(440);
    return levels.some(({ peak, side }) => peak > -55 && peak > side + 15) || levels;
  }, { message: 'Expected a distinct decoded microphone tone' }).toBe(true);
  const expectIsolated = async () => {
    // Both fixture processes play at equal amplitude. Require a distinct
    // music peak and at least 24 dB separation across every audible sink.
    const readings = await measure(880);
    const music = Math.max(...readings.map(row => row.peak));
    const excluded = Math.max(...readings.map(row => row.excluded));
    expect(music).toBeGreaterThan(-55);
    expect(excluded).toBeLessThan(music - 24);
    console.log('Windows picker decoded dB, music and excluded', music.toFixed(1), excluded.toFixed(1));
  };
  return { sinks, tone, expectMic, expectIsolated, measure };
}

test('private voice plays four independent screen windows and returns one at a time', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(150_000);
  const clients = [page];
  try {
    await observeVoice(page);
    await openCreator(page);
    const group = randomUUID();
    await createGroup(page, group);
    await joinCall(page, group);
    for (let i = 1; i <= 4; i++) {
      const client = await browser.newPage({ baseURL });
      clients.push(client);
      await observeVoice(client);
      const invitation = await invite(page, group);
      await start(client, 'Presenter ' + i);
      await joinGroup(client, invitation);
      await joinCall(client, group);
    }
    const viewer = clients[4]!;
    const colors = ['red', 'lime', 'blue', 'magenta'];
    const channels = [0, 1, 2, 0] as const;
    const names: string[] = [];
    for (const [i, color] of colors.entries()) {
      const sender = clients[i]!;
      await installDisplay(sender, color);
      await share(sender);
      names.push(await watchNewShare(viewer));
      await decodedScreen(viewer, names[i]!, channels[i]!);
    }
    expect(new Set(names).size).toBe(4);
    const peerScreens = async (count: number) => {
      await expect.poll(() => mediaPaths(viewer, 'inbound')).toEqual({ direct: Array<string>(count).fill('video'), server: [] });
      await expectVoiceRoutes({ peer_screen_links: count, sfu_screen_sources: 0, requested_links: 0, capacity_links: 0 });
    };
    await peerScreens(4);
    const windows: Page[] = [];
    for (const name of names) {
      await viewer.bringToFront();
      const tool = await screenTool(viewer, name, 'Open in a window');
      const [child] = await Promise.all([viewer.waitForEvent('popup'), tool.click()]);
      windows.push(child);
      await expect(child.locator('main')).toHaveCSS('display', 'grid');
      await expect(screenFrom(child, name)).toHaveJSProperty('muted', true);
    }
    await Promise.all(windows.map((child, i) => decodedScreen(child, names[i]!, channels[i]!)));
    await expect(callView(viewer).getByRole('figure')).toHaveCount(0);
    await pauseShare(clients[2]!);
    await expect(windows[2]!.getByText('Screen paused')).toBeVisible();
    await resumeShare(clients[2]!);
    await decodedScreen(windows[2]!, names[2]!, 2);
    await windows[1]!.close();
    await decodedScreen(viewer, names[1]!, 1);
    await expect(callView(viewer).getByRole('figure')).toHaveCount(1);
    await peerScreens(4);
    await windows[0]!.getByRole('button', { name: 'Bring back to the call' }).click();
    await decodedScreen(viewer, names[0]!, 0);
    await windows[2]!.getByRole('button', { name: 'Stop watching' }).click();
    await expect.poll(() => windows[2]!.isClosed()).toBe(true);
    await expect(watchButtons(viewer)).toHaveCount(1);
    await decodedScreen(windows[3]!, names[3]!, 0);
    await stopShare(clients[3]!);
    await expect.poll(() => windows[3]!.isClosed()).toBe(true);
    await expect(callView(viewer).getByRole('figure')).toHaveCount(2);
    await peerScreens(2);
  } finally {
    await Promise.all(clients.slice(1).map(client => client.context().close()));
  }
});

test('ten profiles exchange audio and watch simultaneous shares after the first speaker leaves', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  const duration = process.env.CLARITY_SOAK_ID ? Number(process.env.CLARITY_VOICE_SOAK_SECONDS) : 0;
  const peers = [page];
  const link = process.env.CLARITY_VOICE_LINK === '1' ? await viewerLink() : undefined;
  const windows = process.env.CLARITY_VOICE_LONG_CAP === '1' ? 5 : 1;
  test.setTimeout(150_000 + duration * 1000 + (link ? 90_000 + (windows - 1) * 12_000 : 0));
  let replacement: Awaited<ReturnType<typeof viewerLink>> | undefined;
  try {
    if (link) replacement = await viewerLink();
    await observeVoice(page);
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    for (let i = 0; i < 10; i++) {
      const user = i ? await browser.newPage({ baseURL }) : page;
      if (i) {
        peers.push(user);
        if (i === 2 && link && replacement) {
          await observeSignaling(user);
          await observeVoice(user, undefined, link.ports);
        } else await observeVoice(user);
        const invitation = await invite(page, name);
        await start(user, 'Speaker ' + (i + 1));
        await joinGroup(user, invitation);
      }
      await joinCall(user, name);
      await unmute(user);
      await open(user);
    }
    await Promise.all(peers.map(async (user, index) => {
      await expect(others(user), 'Remote members at seat ' + (index + 1)).toHaveCount(9);
      await expect.poll(() => receivedEnergy(user), { timeout: 10_000 }).toBeGreaterThan(0);
    }));
    console.log('Ten profiles joined voice after nine invitation redemptions and received audio');
    const second = peers[1]!;
    const viewer = peers[2]!;
    const listener = peers[3]!;
    if (link) {
      await identifyMics(viewer);
      // This viewer opted into forwarding. The other nine people must
      // still use direct routes between themselves.
      await expect.poll(() => mediaPaths(viewer, 'inbound', link.ports), { timeout: 12_000 })
        .toEqual({ direct: [], server: Array<string>(9).fill('audio') });
      await expect.poll(() => mediaPaths(listener, 'inbound'), { timeout: 12_000 })
        .toEqual({ direct: Array<string>(8).fill('audio'), server: ['audio'] });
      await expect.poll(() => sendingCopies(viewer, 'audio')).toBe(1);
    }
    const { sinks, tone } = await observeSinks(viewer);
    await installDisplay(page, 'red');
    await installDisplay(second, 'lime');
    const watch = async (publisher: Page, expected: string) => {
      const account = await watchNewShare(viewer);
      expect(account).toBe(expected);
      // The selection is immediate. With 90 microphone links on this machine,
      // allow one negotiation interval for the new video connection.
      await expect(watchedScreen(viewer, account)).toBeVisible();
      await expect.poll(() => sendingCopies(publisher, 'video'), {
        timeout: 15_000, message: 'Expected one connected video sender for ' + account,
      }).toBe(1);
      return account;
    };
    await share(page, { sound: true });
    const firstAccount = await watch(page, 'Rowan');
    await decodedScreen(viewer, firstAccount, 0);
    await expect.poll(() => liveDisplayTracks(page)).toBe(2);
    const voiceVolume = async () => (await soundOf(viewer, firstAccount)).volume.inputValue();
    const original = await voiceVolume();
    // The display oscillator is 440 Hz. Require decoded PCM at that
    // frequency on a playing sink, independent of the speech tracks.
    await expect.poll(() => tone(440), { timeout: 10_000, message: 'Expected a decoded 440 Hz display tone' }).toBe(true);
    if (!duration && !link && !process.env.CLARITY_VOICE_REMOTE_IP) {
      await closePopups(viewer);
      const audio = await audioSettings(viewer);
      const speakers = audio.getByRole('combobox', { name: 'Speakers', exact: true });
      const [output] = await speakers.selectOption({ index: 1 });
      expect(output).toBeTruthy();
      const routed = () => sinks.evaluate((elements, id) => elements.filter(el =>
        el.srcObject && !el.paused && !el.muted && el.sinkId === id).length, output);
      await expect.poll(routed).toBe(10);
      await viewer.evaluate(() => {
        const devices = navigator.mediaDevices;
        const enumerate = devices.enumerateDevices.bind(devices);
        devices.enumerateDevices = async () => (await enumerate()).filter(d => d.kind !== 'audiooutput');
        devices.dispatchEvent(new Event('devicechange'));
        window.addEventListener('restore-output', () => {
          devices.enumerateDevices = enumerate;
          devices.dispatchEvent(new Event('devicechange'));
        }, { once: true });
      });
      await expect(speakers.locator('option:checked')).toHaveText('Not connected');
      const warning = viewer.getByText(/^Your speakers are gone\./);
      await expect(warning).toContainText('Your microphone is still on.');
      expect(await liveMics(viewer)).toBe(1);
      await expect.poll(() => sinks.evaluate(elements => elements.every(el => el.muted && !el.srcObject))).toBe(true);
      await viewer.evaluate(() => { window.dispatchEvent(new Event('restore-output')); });
      await expect.poll(routed).toBe(10);
      await expect(warning).toHaveCount(0);
      await expect.poll(() => tone(440)).toBe(true);
      await speakers.selectOption({ value: '' });
      await closeDialog(audio);
    }
    const volume = await screenVolume(viewer, firstAccount);
    await volume.press('Home');
    await expect(volume).toHaveValue('0');
    expect(await voiceVolume()).toBe(original);
    await expect.poll(() => sinks.evaluate(elements =>
      elements.some(element => element.srcObject && element.volume === 0 && element.muted))).toBe(true);
    await share(second, { motion: true });
    const secondAccount = await watch(second, 'Speaker 2');
    await decodedScreen(viewer, secondAccount, 1);
    await decodedScreen(viewer, firstAccount, 0);
    const text = screenFrom(viewer, firstAccount);
    const motion = screenFrom(viewer, secondAccount);
    const resolution = (name: string) => screenFrom(viewer, name).evaluate((video: HTMLVideoElement) => [video.videoWidth, video.videoHeight]);
    await expect.poll(() => resolution(firstAccount)).toEqual(qualityLab ? [1920, 1080] : [640, 360]);
    if (qualityLab) {
      const contrast = await glyphFidelity(text);
      await expect.poll(() => resolution(secondAccount)).toEqual([1920, 1080]);
      await viewer.bringToFront();
      await motion.scrollIntoViewIfNeeded();
      const motionFps = await motion.evaluate(async (video: HTMLVideoElement) => {
        const start = performance.now();
        let frames = 0;
        const count = () => {
          frames++;
          handle = video.requestVideoFrameCallback(count);
        };
        let handle = video.requestVideoFrameCallback(count);
        await new Promise(resolve => setTimeout(resolve, 3000));
        video.cancelVideoFrameCallback(handle);
        return frames * 1000 / (performance.now() - start);
      });
      console.log('1080p normalized glyph fidelity', contrast.toFixed(3), 'motion fps', motionFps.toFixed(1));
      expect(contrast).toBeGreaterThan(0.80);
      expect(motionFps).toBeGreaterThan(20);
      expect(await resolution(secondAccount)).toEqual([1920, 1080]);
    }
    // Exercise the original connection before any network interruption.
    if (qualityLab && !duration && !link) {
      test.setTimeout(270_000);
      for (let cycle = 0; cycle < 4; cycle++) {
        for (const mode of ['saving', 'auto'] as const) {
          await checkTextSwitch(page, viewer, firstAccount, cycle + 1, mode);
        }
        await expect.poll(() => advancingMics(listener)).toBe(9);
      }
    }
    if (link && replacement) {
      await verifyMediaPath(link, motion);
      const mutedBytes = await mutedShareBytes(link, motion);
      console.log('Bytes received in one second of muted display audio', mutedBytes);
      expect(mutedBytes).toBe(0);
      await (await screenVolume(viewer, firstAccount)).press('End');
      await expect.poll(() => tone(440), { timeout: 10_000 }).toBe(true);
      expect(await voiceVolume()).toBe(original);
      await (await soundOf(viewer, firstAccount)).mute.check();
      await verifyLocalMute(link, motion);
      await expect.poll(() => advancingMics(listener)).toBe(9);
      await (await soundOf(viewer, firstAccount)).mute.uncheck();
      await closePopups(viewer);
      await verifyMediaPath(link, motion);
      const before = await recoveryCounts(viewer);
      expect(before.peers).toBeGreaterThan(0);
      expect(before.peers).toBeLessThanOrEqual(link.ports.length);
      expect(await liveMics(viewer)).toBe(1);
      await replaceRoutes(viewer, replacement.ports);
      const cut = performance.now();
      // Permanently discard both directions on the old ICE paths.
      // Keep signaling up and leave the publisher sessions untouched.
      link.disconnect();
      await expect(callPanel(viewer).getByText('Reconnecting…', { exact: true })).toBeVisible({ timeout: 30_000 });
      await expect(inCall(viewer)).toHaveCount(0);
      console.log('Viewer reported UDP interruption (ms)', Math.round(performance.now() - cut));
      await expect.poll(() => liveMics(viewer), { timeout: 45_000 }).toBe(0);
      console.log('Viewer stopped capture after UDP loss (ms)', Math.round(performance.now() - cut));
      await expect(inCall(viewer)).toBeVisible({ timeout: 30_000 });
      await muted(viewer);
      await expect(watchButtons(viewer)).toHaveCount(2);
      await identifyMics(viewer);
      expect(await recoveryCounts(viewer)).toEqual({ ...before, peers: before.peers * 2 });
      expect(await liveMics(viewer)).toBe(0);
      console.log('Nine microphone streams recovered muted (ms)', Math.round(performance.now() - cut));
      for (const account of [firstAccount, secondAccount]) {
        await callView(viewer).getByRole('button', { name: 'Watch ' + account, exact: true }).click();
      }
      await decodedScreen(viewer, firstAccount, 0);
      await decodedScreen(viewer, secondAccount, 1);
      await verifyMediaPath(replacement, motion);
      await expect.poll(() => advancingMics(listener)).toBe(8);
      await unmute(viewer);
      await expect.poll(() => liveMics(viewer)).toBe(1);
      await expect.poll(() => advancingMics(listener), { timeout: 10_000 }).toBe(9);
      await verifyMediaPath(replacement, motion);
      console.log('Both screens and explicit microphone reopen verified on replacement path');
    }
    if (!duration) {
      await chooseQuality(viewer, firstAccount, 'saving');
      const textStats = await screenStats(viewer, firstAccount);
      if (qualityLab) {
        await expect(textStats).toHaveText(arriving('1920 × 1080', '[1-6]'), { timeout: 15_000 });
        expect(await glyphFidelity(text)).toBeGreaterThan(0.80);
      } else {
        await expect.poll(() => resolution(firstAccount), { timeout: 15_000 }).toEqual([320, 180]);
        await expect(textStats).toHaveText(arriving('320 × 180'), { timeout: 12_000 });
      }
      await expect.poll(() => resolution(secondAccount)).toEqual(qualityLab ? [1920, 1080] : [640, 360]);
      await chooseQuality(viewer, firstAccount, 'auto');
      await expect.poll(() => resolution(firstAccount), { timeout: 15_000 }).toEqual(qualityLab ? [1920, 1080] : [640, 360]);
      if (qualityLab) {
        await expect(await screenStats(viewer, firstAccount)).toHaveText(arriving('1920 × 1080', '(?:[89]|1[0-2])'), { timeout: 15_000 });
        await chooseQuality(viewer, secondAccount, 'saving');
        await expect.poll(() => resolution(secondAccount), { timeout: 15_000 }).toEqual([960, 540]);
        await expect(await screenStats(viewer, secondAccount)).toHaveText(arriving('960 × 540'), { timeout: 12_000 });
        expect(await resolution(firstAccount)).toEqual([1920, 1080]);
        await chooseQuality(viewer, secondAccount, 'auto');
        await expect.poll(() => resolution(secondAccount), { timeout: 15_000 }).toEqual([1920, 1080]);
      }
    } else {
      const sound = await screenVolume(viewer, firstAccount);
      await sound.press('End');
      await expect(sound).toHaveValue('100');
      await sustainCall(peers, name, duration);
    }
    await closePopups(viewer);
    if (replacement) await exerciseLink(viewer, replacement, text, motion, page, second, windows);
    await expect(watchButtons(listener)).toHaveCount(2);
    const videoBytes = await listener.evaluate(async () => {
      let bytes = 0;
      for (const peer of (window as unknown as { peers: RTCPeerConnection[] }).peers) {
        (await peer.getStats()).forEach((row: { type: string; kind?: string; bytesReceived?: number }) => {
          if (row.type === 'inbound-rtp' && row.kind === 'video') bytes += row.bytesReceived ?? 0;
        });
      }
      return bytes;
    });
    expect(videoBytes).toBe(0);
    const pip = await viewer.evaluate(() => document.pictureInPictureEnabled);
    if (process.env.CLARITY_REQUIRE_PIP === '1') expect(pip, 'Picture-in-picture support is required').toBe(true);
    const popOutFirst = async () => {
      await viewer.bringToFront();
      await (await screenTool(viewer, firstAccount, 'Picture in picture')).click();
      await expect.poll(() => viewer.evaluate(() => document.pictureInPictureElement?.getAttribute('aria-label')))
        .toBe('Screen from ' + firstAccount);
    };
    const expectInline = () => expect.poll(() => viewer.evaluate(() => document.pictureInPictureElement === null)).toBe(true);
    if (pip) {
      const energyBeforePopOut = await receivedEnergy(viewer);
      await popOutFirst();
      await decodedScreen(viewer, secondAccount, 1);
      await viewer.evaluate(() => document.exitPictureInPicture());
      await expectInline();
      await decodedScreen(viewer, firstAccount, 0);
      await decodedScreen(viewer, secondAccount, 1);
      await expect.poll(() => receivedEnergy(viewer)).toBeGreaterThan(energyBeforePopOut);
      console.log('Picture-in-picture opened and closed with both shares and voice active');
      // Its own window stays open through a pause.
      await popOutFirst();
      await pauseShare(page);
      const window = () => viewer.evaluate(() => (document.pictureInPictureElement as HTMLVideoElement | null)?.videoWidth);
      await expect.poll(window).toBe(960);
      await decodedScreen(viewer, secondAccount, 1);
      await resumeShare(page);
      await expect.poll(window).not.toBe(960);
      await viewer.evaluate(() => document.exitPictureInPicture());
      await expectInline();
      await decodedScreen(viewer, firstAccount, 0);
    }
    await pauseShare(page);
    await expect(screenFrom(viewer, firstAccount)).toHaveCount(0);
    await decodedScreen(viewer, secondAccount, 1);
    await resumeShare(page);
    await decodedScreen(viewer, firstAccount, 0);
    // The new source takes over what is watched, so nobody has to watch again.
    await changeShare(page);
    await decodedScreen(viewer, firstAccount, 2);
    await expect.poll(() => liveDisplayTracks(page)).toBe(2);
    await expect(watchButtons(viewer)).toHaveCount(0);
    await decodedScreen(viewer, secondAccount, 1);
    await (await screenTool(viewer, secondAccount, 'Stop watching')).click();
    await expect(screenFrom(viewer, secondAccount)).toHaveCount(0);
    await watch(second, secondAccount);
    await decodedScreen(viewer, secondAccount, 1);
    if (pip) await popOutFirst();
    await leaveCall(page);
    await expect.poll(() => liveMics(page)).toBe(0);
    await expect.poll(() => liveDisplayTracks(page)).toBe(0);
    // Capture stops locally before the viewer learns of the departure.
    // Once the viewer removes the video, its window must close on its own.
    await expect(screenFrom(viewer, firstAccount)).toHaveCount(0, { timeout: 12_000 });
    if (pip) await expectInline();
    await decodedScreen(viewer, secondAccount, 1);
    await stopShare(second);
    await expect.poll(() => liveDisplayTracks(second)).toBe(0);
    await expect(screenFrom(viewer, secondAccount)).toHaveCount(0);
    await open(second);
    await Promise.all(peers.slice(1).map(async user => {
      await expect(others(user)).toHaveCount(8);
      const baseline = await receivedEnergy(user);
      await expect.poll(() => receivedEnergy(user), { timeout: 10_000 }).toBeGreaterThan(baseline);
    }));
  } finally {
    link?.close();
    replacement?.close();
    await Promise.all(peers.slice(1).map(p => p.close()));
  }
});

test('private voice closes capture on roster loss while a refresh is stalled', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  await observeVoice(page);
  let hold = false;
  let release: (() => void) | undefined;
  let leaves = 0;
  await page.routeWebSocket('**/api/v1/groups*', socket => {
    const server = socket.connectToServer();
    socket.onMessage(data => {
      const command = typeof data === 'string'
        ? (JSON.parse(data) as { command?: { type: string } }).command?.type : undefined;
      if (command === 'leaveVoice') leaves++;
      if (hold && command === 'list') {
        hold = false;
        // Keep the real call alive at the relay. Only the pushed roster
        // tells the browser to stop before the delayed list restores access.
        release = () => server.send(data);
        socket.send(JSON.stringify({ requestId: 0, result: {
          type: 'ok', reply: { type: 'snapshot', groups: [] },
        } }));
        return;
      }
      server.send(data);
    });
  });
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await joinCall(page, name);
  await unmute(page);
  await expect.poll(() => liveMics(page)).toBe(1);
  hold = true;
  await comeBack(page);
  await expect.poll(() => typeof release).toBe('function');
  await expect.poll(() => liveMics(page), { timeout: 5000 }).toBe(0);
  await expect(callView(page).getByRole('alert')).toContainText('you no longer have access');
  await expect(callPanel(page)).toHaveCount(0);
  expect(leaves).toBe(0);
  release!();
  await groupTile(page, name).click();
  await expect(channelRow(page, name, 'Lounge')).toBeEnabled();
  await expect.poll(() => leaves).toBe(1);
  await expect(inCall(page)).toHaveCount(0);
  expect(await liveMics(page)).toBe(0);
});

test('switching channel releases the microphone and requires a fresh unmute', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await addChannel(page, name, 'Study', 'voice');
  await joinCall(page, name);
  await unmute(page);
  await expect.poll(() => liveMics(page)).toBe(1);
  await joinCall(page, name, 'Study');
  await expect(channelRow(page, name, 'Study')).toHaveAttribute('aria-current', 'true');
  await expect(channelRow(page, name, 'Lounge')).not.toHaveAttribute('aria-current', 'true');
  await muted(page);
  await expect.poll(() => liveMics(page)).toBe(0);
  await leaveCall(page);
  await expect(callPanel(page)).toHaveCount(0);
});

async function enterSwitchLab(page: Page) {
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await addChannel(page, name, 'Study', 'voice');
  const invitation = await invite(page, name);
  await joinCall(page, name);
  return { invitation, name };
}

async function switchAndRemove(page: Page, group: string,
  native: ReturnType<typeof startVoicePeer>, initial: 'Study' | 'Lounge', switches: number) {
  const { peer, read, wait } = native;
  // Exercise overlapping teardown and rejoin with live audio in both
  // directions. Each switch must retire the old seat and microphone.
  const destinations = initial === 'Study' ? ['Lounge', 'Study'] as const : ['Study', 'Lounge'] as const;
  for (let index = 0; index < switches; index++) {
    const destination = destinations[index % 2]!;
    await test.step('Live switch ' + (index + 1) + ' to ' + destination, async () => {
      const moving = read().length;
      peer.stdin.write(destination + '\n');
      await wait('Switching', moving);
      await wait('Connected', moving);
      await expect(others(page)).toHaveCount(0);
      await joinCall(page, group, destination);
      await expect(others(page)).toHaveCount(1, { timeout: 12_000 });
      await page.waitForTimeout(900);
      expect(read().slice(moving)).not.toContain('Publishing');
      expect(await liveMics(page)).toBe(0);
      expect(await receivedEnergy(page)).toBe(0);
      const fresh = read().length;
      peer.stdin.write('speak\n');
      await wait('Publishing', fresh);
      await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
      const listening = read().length;
      await unmute(page);
      await wait('Audio', listening);
    });
  }
  await removeNative(page, group, native);
}

async function removeNative(page: Page, group: string, native: ReturnType<typeof startVoicePeer>) {
  await groupSettings(page, group, 'Members');
  // The peer shares no name, so everyone sees its friend code.
  const label = await page.getByRole('button', { name: /^Options for clr-/ }).getAttribute('aria-label');
  const person = label!.slice('Options for '.length);
  await ban(page, group, person);
  await groupSettings(page, group, 'Banned');
  await expect(page.getByRole('button', { name: 'Unban ' + person })).toBeVisible();
  await native.wait('Ended');
  await native.finish();
  await showCall(page);
  await expect(others(page)).toHaveCount(0);
}

async function sentScreenFrames(page: Page) {
  return page.evaluate(async () => {
    let frames = 0;
    for (const peer of (window as unknown as { peers: RTCPeerConnection[] }).peers) {
      if (peer.connectionState !== 'connected') continue;
      (await peer.getStats()).forEach((row: { type: string; kind?: string; framesSent?: number }) => {
        if (row.type === 'outbound-rtp' && row.kind === 'video') frames += row.framesSent ?? 0;
      });
    }
    return frames;
  });
}

for (const profile of ['text', 'motion'] as const) test('isolated native screen resume with ' + profile, async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_RESUME_ONLY !== '1', 'Requires the isolated --resume-only lab');
  test.setTimeout(120_000);
  const { name, invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  const { peer, read, wait } = native;
  try {
    peer.stdin.write(codeOf(invitation) + '\n');
    await wait('Connected');
    await unmute(page);
    await wait('Audio');
    const motion = profile === 'motion';
    await installDisplay(page, motion ? 'lime' : 'red');
    await share(page, { motion, sound: true });
    await wait('Screen available');
    peer.stdin.write('watch\n');
    await Promise.all([wait(motion ? 'Green frame' : 'Red frame'), wait('ScreenSound')]);
    const cycles = process.env.CLARITY_VOICE_RESUME_STRESS === '1' ? 24 : 8;
    for (let cycle = 1; cycle <= cycles; cycle++) {
      await test.step('Resume ' + cycle, async () => {
        const pause = read().length;
        await pauseShare(page);
        await wait('Screen paused', pause);
        // Change the capture while paused so a retained frame cannot pass.
        const green = cycle % 2 === (motion ? 0 : 1);
        const enabled = () => page.evaluate(() => (window as unknown as DisplayWindow).displays
          .filter(track => track.readyState === 'live').map(track => track.enabled));
        expect(await enabled()).toEqual([false, false]);
        await page.evaluate(color => { (window as unknown as DisplayWindow).displayFill = color; }, green ? 'lime' : 'red');
        await page.waitForTimeout(500);
        const quiet = read().length;
        await wait('Audio', quiet);
        await page.waitForTimeout(600);
        expect(read().slice(quiet)).not.toMatch(/ScreenSound|Red frame|Green frame/u);
        const sent = await sentScreenFrames(page);
        const resume = read().length;
        const start = Date.now();
        await resumeShare(page);
        const frame = green ? 'Green frame' : 'Red frame';
        try {
          await Promise.all([wait('Watching screen', resume), wait(frame, resume), wait('ScreenSound', resume), wait('Audio', resume)]);
        } catch (error) {
          const output = read().slice(resume);
          console.log('Resume signals', {
            sent: (await sentScreenFrames(page)) - sent, enabled: await enabled(),
            watching: output.includes('Watching screen'), audio: output.includes('Audio'),
            sound: output.includes('ScreenSound'), frames: output.match(/(?:Red|Green) frame/gu)?.length ?? 0,
            samples: output.match(/Display \d+ kbps \d+ decoded/gu)?.slice(-10),
          });
          throw error;
        }
        expect(await enabled()).toEqual([true, true]);
        const signals = read().slice(resume);
        const recovery = signals.includes('Retrying screen') ? 'retried' : signals.includes('Refreshing screen') ? 'refreshed' : 'direct';
        console.log(profile, 'resume', cycle, 'verified after', Date.now() - start, 'ms', recovery);
        const fresh = read().length;
        await Promise.all([wait(frame, fresh), wait('ScreenSound', fresh)]);
        expect(read().slice(resume)).not.toContain('Recovering');
      });
    }
    await stopShare(page);
    await expect.poll(() => liveDisplayTracks(page)).toBe(0);
    await removeNative(page, name, native);
  } finally {
    native.close();
  }
});

test('isolated native channel switches with live audio', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_SWITCH_ONLY !== '1', 'Requires the isolated --switch-only lab');
  test.setTimeout(100_000);
  const { name, invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  try {
    native.peer.stdin.write(codeOf(invitation) + '\n');
    await native.wait('Connected');
    await unmute(page);
    await native.wait('Audio');
    native.peer.stdin.write('speak\n');
    await native.wait('Publishing');
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
    for (let attempt = 1; attempt <= 3; attempt++) {
      await test.step('Leave and immediately rejoin Lounge ' + attempt, async () => {
        const mark = native.read().length;
        native.peer.stdin.write('rejoin\n');
        await native.wait('Rejoining', mark);
        await native.wait('Connected', mark);
        await native.wait('Audio', mark);
        // The browser remains in Lounge and retains earlier inbound stats.
        const baseline = await receivedEnergy(page);
        await page.waitForTimeout(500);
        expect(await receivedEnergy(page)).toBe(baseline);
        expect(native.read().slice(mark)).not.toContain('Publishing');
        const publish = native.read().length;
        native.peer.stdin.write('speak\n');
        await native.wait('Publishing', publish);
        await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(baseline);
      });
    }
    await switchAndRemove(page, name, native, 'Lounge', 9);
  } finally {
    native.close();
  }
});

const screenAudience = (count: number) => `Audience(ScreenAudience { count: ${count} })`;

test('native voice peer routes a screen to an older viewer only after Watch', async ({ page }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1' || !!process.env.CLARITY_VOICE_RELAY || !!process.env.CLARITY_TEST_PICKER,
    'Requires the synthetic GStreamer peer');
  test.setTimeout(90_000);
  await withoutPeerTicket(page);
  const { invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  const { peer, read, wait } = native;
  try {
    peer.stdin.write(codeOf(invitation) + '\n');
    await wait('Connected');
    peer.stdin.write('server\nsound\n');
    await wait('Sharing(Live(');
    await wait(screenAudience(0));
    await expect(watchButtons(page)).toHaveCount(1, { timeout: 12_000 });
    expect(await mediaPaths(page, 'inbound')).toEqual({ direct: [], server: [] });
    for (const end of ['stop', 'leave']) {
      const mark = read().length;
      const account = await watchNewShare(page);
      await wait('Routing Server', mark);
      await wait(screenAudience(1), mark);
      const video = screenFrom(page, account);
      await expect.poll(() => video.evaluate((v: HTMLVideoElement) =>
        v.getVideoPlaybackQuality().totalVideoFrames), { timeout: 12_000 }).toBeGreaterThan(2);
      await expect.poll(() => mediaPaths(page, 'inbound')).toEqual({ direct: [], server: ['audio', 'video'] });
      const stop = read().length;
      if (end === 'stop') await (await screenTool(page, account, 'Stop watching')).click();
      else await leaveCall(page);
      await wait('Routing Idle', stop);
      await wait(screenAudience(0), stop);
    }
    peer.stdin.write('stop-screen\n');
    await wait('Sharing(Idle)');
  } finally {
    native.close();
  }
});

test('native voice peer reacts to packet loss on two watched screens', async ({ page, browser, baseURL, browserName }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1' || !!process.env.CLARITY_VOICE_RELAY || !!process.env.CLARITY_TEST_PICKER ||
    browserName !== 'chromium', 'Requires the local native publisher and two Chromium receivers');
  test.setTimeout(100_000);
  const friend = await browser.newPage({ baseURL });
  const viewers = [page, friend];
  const shapers = await Promise.all(viewers.map(packetShaper));
  const native = startVoicePeer('', false);
  try {
    await Promise.all(viewers.map(p => observeVoice(p)));
    await openCreator(page);
    const name = randomUUID();
    await createGroup(page, name);
    await start(friend, 'Mara');
    await joinGroup(friend, await invite(page, name));
    native.peer.stdin.write(codeOf(await invite(page, name)) + '\n');
    await native.wait('Connected');
    await Promise.all(viewers.map(p => joinCall(p, name)));
    native.peer.stdin.write('sound\n');
    await native.wait('Sharing(Live(');
    // One native upload fan-out, two independently impaired video paths.
    // The desktop has to decide from the unmodified RTCP reports.
    await Promise.all(shapers.map(s => s.loss(12)));
    const accounts = await Promise.all(viewers.map(watchNewShare));
    const direct = { direct: ['audio', 'video'], server: [] };
    const forwarded = { direct: [], server: ['audio', 'video'] };
    const paths = () => Promise.all(viewers.map(p => mediaPaths(p, 'inbound')));
    await expect.poll(paths, { timeout: 12_000 }).toEqual([direct, direct]);
    await expect.poll(async () => Math.min(...await Promise.all(viewers.map(p => receivedLoss(p, 'video')))),
      { timeout: 8000 }).toBeGreaterThan(0);
    await expect.poll(() => native.read().includes('Routing Server { capacity: true }'), { timeout: 42_000 }).toBe(true);
    await Promise.all(shapers.map(s => s.loss(0)));
    await expect.poll(paths, { timeout: 15_000 }).toEqual([forwarded, forwarded]);
    for (const [i, viewer] of viewers.entries()) {
      const frames = () => screenFrom(viewer, accounts[i]!).evaluate((v: HTMLVideoElement) => v.getVideoPlaybackQuality().totalVideoFrames);
      await expect.poll(frames, { timeout: 10_000 }).toBeGreaterThan(await frames());
    }
    await (await screenTool(friend, accounts[1]!, 'Stop watching')).click();
    await expect.poll(paths, { timeout: 15_000 }).toEqual([direct, { direct: [], server: [] }]);
    expect(native.read()).not.toContain('Recovering');
  } finally {
    native.close();
    await Promise.all(shapers.map(s => s.detach()));
    await friend.close();
  }
});

test('native voice peer routes two simultaneous desktop shares and microphones directly', async ({ page }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1' || !!process.env.CLARITY_VOICE_RELAY || !!process.env.CLARITY_TEST_PICKER,
    'Requires two synthetic GStreamer peers');
  test.setTimeout(110_000);
  // The browser creates the group but never joins the call.
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const first = startVoicePeer('', false, true);
  const second = startVoicePeer('', false, true);
  const clients = [first, second];
  try {
    for (const client of clients) {
      client.peer.stdin.write(codeOf(await invite(page, name)) + '\n');
      await client.wait('Connected');
    }
    for (const client of clients) client.peer.stdin.write('speak\n');
    await Promise.all(clients.map(client => client.wait('\nAudio\n')));
    for (const client of clients) client.peer.stdin.write('sound\n');
    await Promise.all(clients.map(async client => {
      await client.wait('Sharing(Live(');
      await client.wait('Screen available');
      expect(client.read()).not.toContain('Routing Server');
      expect(client.read()).not.toContain('ScreenSound');
    }));
    console.log('Desktop screen codecs', clients.map(c => c.read().includes('Sharing(Live(Av1))') ? 'AV1' : 'VP8'));
    for (const client of clients) client.peer.stdin.write('watch\n');
    for (const route of ['initial', 'server', 'peer-first']) {
      const start = clients.map(client => client.read().length);
      if (route !== 'initial') {
        first.peer.stdin.write(route + '\n');
        const expected = route === 'server' ? 'Routing Server' : 'Routing Peer';
        await Promise.all(clients.map((client, i) => client.wait(expected, start[i])));
      }
      await Promise.all(clients.map(async client => {
        const since = client.read().length;
        await client.wait('Measured 640x360', since);
        const next = client.read().length;
        await Promise.all([client.wait('\nAudio\n', next), client.wait('ScreenSound', next), client.wait('Measured 640x360', next)]);
        expect(client.read()).not.toContain('Recovering');
      }));
    }
    const watching = clients.map(client => client.read().length);
    for (const client of clients) client.peer.stdin.write('unwatch\n');
    await Promise.all(clients.map(async (client, i) => {
      await client.wait('Screen available', watching[i]);
      const since = client.read().length;
      await client.wait('\nAudio\n', since);
      expect(client.read().slice(since)).not.toContain('ScreenSound');
    }));
  } finally {
    for (const client of clients) client.close();
  }
});

test('native voice peer routes both microphones and watched screens across a live server handoff', async ({ page }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1' || !!process.env.CLARITY_VOICE_RELAY || !!process.env.CLARITY_TEST_PICKER,
    'Requires the direct-capable synthetic GStreamer peer');
  test.setTimeout(130_000);
  const { invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  const { peer, read, wait } = native;
  try {
    peer.stdin.write(codeOf(invitation) + '\n');
    await wait('Connected');
    await unmute(page);
    await wait('Audio');
    peer.stdin.write('speak\n');
    await wait('Publishing');
    await expect.poll(() => receivedEnergy(page), { timeout: 12_000 }).toBeGreaterThan(0);
    peer.stdin.write('sound\n');
    await wait('Sharing(Live(');
    await expect(watchButtons(page)).toHaveCount(1);
    await expect.poll(() => mediaPaths(page, 'inbound')).toEqual({ direct: ['audio'], server: [] });
    await wait(screenAudience(0));
    const account = await watchNewShare(page);
    await wait(screenAudience(1));
    const watching = read().length;
    await installDisplay(page, 'red');
    await share(page, { sound: true });
    await wait('Screen available');
    peer.stdin.write('watch\n');
    for (const route of ['initial', 'server', 'peer-first']) {
      const mark = read().length;
      if (route !== 'initial') {
        peer.stdin.write(route + '\n');
        await wait(route === 'server' ? 'Routing Server' : 'Routing Peer', mark);
      }
      const server = route === 'server';
      const uploads = ['audio', 'video'];
      const streams = ['audio', 'audio', 'video'];
      await expect.poll(() => mediaPaths(page), { timeout: 15_000 }).toEqual({
        direct: server ? [] : uploads, server: server ? uploads : [],
      });
      await expect.poll(() => mediaPaths(page, 'inbound'), { timeout: 15_000 }).toEqual({
        direct: server ? [] : streams, server: server ? streams : [],
      });
      const since = read().length;
      await test.step('Native playback on ' + route, async () => {
        await Promise.all([wait('Red frame', since), wait('ScreenSound', since), wait('Audio', since)]);
      });
      const played = () => screenFrom(page, account).evaluate((v: HTMLVideoElement) => v.getVideoPlaybackQuality().totalVideoFrames);
      await expect.poll(played, { timeout: 10_000 }).toBeGreaterThan(await played());
      expect(read().slice(mark)).not.toContain('Recovering');
    }
    // Switching between direct and forwarded routes must not announce another viewer.
    expect(read().slice(watching)).not.toContain('Audience(');
    const stop = read().length;
    await (await screenTool(page, account, 'Stop watching')).click();
    await wait(screenAudience(0), stop);
    await expect.poll(() => mediaPaths(page, 'inbound')).toEqual({ direct: ['audio'], server: [] });
    peer.stdin.write('stop-screen\n');
    await stopShare(page);
    await leaveCall(page);
  } finally {
    native.close();
  }
});

test('native voice peer and browser exchange audio, recover muted and enforce removal', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1', 'Requires the synthetic GStreamer voice peer');
  test.setTimeout(170_000);
  const { invitation, name } = await enterSwitchLab(page);
  await channelRow(page, name, 'general').click();
  const chat = messages(page);
  await say(chat, 'Browser ready');
  await expect(messageWith(chat, 'Browser ready')).toBeVisible();
  const tag = process.env.CLARITY_TEST_PICKER === '1' ? randomUUID().replaceAll('-', '').slice(0, 16) : '';
  const native = startVoicePeer(tag, true);
  const { peer, read, wait, close } = native;
  const { tone, expectMic, expectIsolated, measure } = await observeSinks(page);
  const nativeScreen = async (command: 'share' | 'motion' | 'sound' | 'picker') => {
    const withAudio = command === 'sound' || command === 'picker';
    const audible = async () => command === 'picker'
      ? (await measure(880)).some(row => row.peak > -55)
      : tone(880);
    const mark = read().length;
    peer.stdin.write(command + '\n');
    await wait('Sharing(Live(', mark);
    const codec = read().slice(mark).includes('Sharing(Live(Av1))') ? 'AV1' : 'VP8';
    if (command === 'share') expect(codec).toBe('VP8');
    else if (process.env.CLARITY_EXPECT_AV1 === '1') expect(codec).toBe('AV1');
    await showCall(page);
    const account = await watchNewShare(page);
    const video = screenFrom(page, account);
    const frames = () => video.evaluate((v: HTMLVideoElement) => v.getVideoPlaybackQuality().totalVideoFrames);
    await expect(video).toBeVisible();
    await expect.poll(frames, { timeout: 12_000 }).toBeGreaterThan(2);
    await wait(screenAudience(1), mark);
    await expect.poll(() => video.evaluate(async (v: HTMLVideoElement) => {
      const stream = v.srcObject;
      if (!(stream instanceof MediaStream)) return;
      const id = stream.getVideoTracks()[0]?.id;
      for (const pc of (window as unknown as { peers: RTCPeerConnection[] }).peers) {
        if (pc.connectionState !== 'connected') continue;
        const stats: ReadonlyMap<string, {
          type: string; trackIdentifier?: string; framesDecoded?: number; codecId?: string; mimeType?: string;
        }> = await pc.getStats();
        for (const row of stats.values()) {
          if (row.type === 'inbound-rtp' && row.trackIdentifier === id && row.codecId && (row.framesDecoded ?? 0) > 2) {
            return stats.get(row.codecId)?.mimeType;
          }
        }
      }
    })).toBe('video/' + codec);
    if (withAudio) {
      const speech = async () => (await soundOf(page, account)).volume.inputValue();
      const before = await speech();
      // The synthetic microphone is 440 Hz and the selected app is 880 Hz.
      await expect.poll(audible, { timeout: 10_000, message: 'Expected decoded native app audio' }).toBe(true);
      if (command === 'picker') await expectIsolated();
      // The test tone plays on the left only.
      else await expect.poll(async () => {
        const [sound] = (await measure(880)).filter(row => row.peak > -32);
        return sound && sound.left - sound.right;
      }, { message: 'Expected the native app audio in stereo' }).toBeGreaterThan(20);
      const volume = await screenVolume(page, account);
      await volume.press('Home');
      await expect(volume).toHaveValue('0');
      await expect.poll(audible).toBe(false);
      await expectMic();
      expect(await speech()).toBe(before);
      await (await screenVolume(page, account)).press('End');
      await expect.poll(audible).toBe(true);
      await closePopups(page);
    }
    if (command !== 'motion') {
      if (command === 'share') expect(await receivedEnergy(page)).toBe(0);
      peer.stdin.write('pause-screen\n');
      await wait('Sharing(Paused(', mark);
      await expect(video).toHaveCount(0);
      if (withAudio) {
        await expect.poll(audible).toBe(false);
        await expectMic();
      }
      peer.stdin.write('resume-screen\n');
      await expect(video).toBeVisible();
      await expect.poll(frames, { timeout: 12_000 }).toBeGreaterThan(2);
    }
    if (withAudio) await expect.poll(audible).toBe(true);
    if (command === 'picker') await expectIsolated();
    peer.stdin.write('stop-screen\n');
    await wait('Sharing(Idle)', mark);
    await expect(video).toHaveCount(0);
    await expect(watchButtons(page)).toHaveCount(0);
    if (withAudio) {
      await expect.poll(audible).toBe(false);
      await expectMic();
    }
    expect(read().slice(mark)).not.toContain('Recovering');
  };
  try {
    peer.stdin.write(codeOf(invitation) + '\n');
    await wait('Connected');
    await expect(messageWith(chat, 'Native ready')).toBeVisible({ timeout: 12_000 });
    peer.stdin.write('edit\n');
    await expect(messageWith(chat, 'Native updated')).toBeVisible({ timeout: 12_000 });
    await expect(chat.getByText('Native ready')).toHaveCount(0);
    peer.stdin.write('delete\n');
    await expect(chat.getByText('Native updated')).toHaveCount(0, { timeout: 12_000 });
    await expect(messageWith(chat, 'Browser ready')).toBeVisible();
    const picture = await page.evaluate(() => {
      const canvas = document.createElement('canvas');
      canvas.width = 640;
      canvas.height = 360;
      const pen = canvas.getContext('2d')!;
      pen.fillStyle = 'teal';
      pen.fillRect(0, 0, 640, 360);
      return canvas.toDataURL();
    });
    await chat.getByLabel('Choose a file').setInputFiles({
      name: 'browser.png', mimeType: 'image/png', buffer: Buffer.from(picture.split(',')[1]!, 'base64'),
    });
    await sendButton(chat).click();
    await expect(chat.getByText('File shared.')).toBeVisible();
    peer.stdin.write('files\n');
    await wait('Files exchanged');
    const nativeFile = messageWith(chat, 'native.txt');
    await expect(nativeFile).toHaveCount(1, { timeout: 12_000 });
    const saving = page.waitForEvent('download', { timeout: 12_000 });
    await nativeFile.getByRole('button', { name: 'Download native.txt' }).click();
    const saved = await saving;
    const output: Buffer[] = [];
    for await (const chunk of await saved.createReadStream()) output.push(chunk as Buffer);
    expect(Buffer.concat(output).equals(Buffer.alloc(8193, 'n'))).toBe(true);
    await saved.delete();
    await goHome(page);
    await directRows(page).click();
    await page.getByRole('button', { name: 'Accept', exact: true }).click();
    const direct = page.getByRole('region', { name: /^Messages with clr-/ });
    await composer(direct).fill('Private browser note ');
    await mention(direct, /^clr-/);
    await sendButton(direct).click();
    const note = messageWith(direct, 'Private browser note');
    await expect(note).toBeVisible();
    await react(note, 'Party popper');
    await expect(reactions(note)).toHaveAccessibleName('Party popper, 1: you');
    await expect(reactions(note)).toHaveAttribute('aria-pressed', 'true');
    peer.stdin.write('direct\n');
    const answer = messageWith(direct, 'Private native reply');
    await expect(answer).toBeVisible({ timeout: 12_000 });
    await expect(answer.locator('.message__quote')).toContainText('Private browser note');
    await expect(answer.getByText('Mentioned you')).toBeVisible();
    await conversationMenu(direct, 'End conversation');
    await confirm(page, 'End conversation');
    await expect(direct).toHaveCount(0);
    await expect(directRows(page)).toHaveCount(0);
    peer.stdin.write('archive\n');
    await wait('Archive cleared');
    // Exceed both the first signaling heartbeat deadline and the lab's
    // initial TURN lifetime before starting native capture.
    await page.waitForTimeout(21_000);
    await nativeScreen('motion');
    await nativeScreen('share');
    await nativeScreen('motion');
    await unmute(page);
    await wait('Audio');
    await wait('RemoteMic Open');
    await installDisplay(page, 'red');
    const shareMark = read().length;
    await share(page, { sound: true });
    await wait('Screen available', shareMark);
    expect(read()).not.toContain('Red frame');
    peer.stdin.write('watch\n');
    await wait('Red frame');
    await wait('Audio', read().length);
    await wait('ScreenSound');
    const verifySilence = async (silent: string, playing: string) => {
      await page.waitForTimeout(500);
      const start = read().length;
      await wait(playing, start);
      await page.waitForTimeout(600);
      expect(read().slice(start)).not.toContain(silent);
    };
    peer.stdin.write('silent-screen\n');
    await verifySilence('ScreenSound', 'Audio');
    peer.stdin.write('restore-screen\n');
    await wait('ScreenSound', read().length);
    peer.stdin.write('quiet\n');
    await verifySilence('Audio', 'ScreenSound');
    peer.stdin.write('restore\n');
    await wait('Audio', read().length);
    const deafenScreen = read().length;
    peer.stdin.write('deafen\n');
    await wait('Deafened', deafenScreen);
    await page.waitForTimeout(500);
    const mutedMix = read().length;
    await wait('Red frame', mutedMix);
    await page.waitForTimeout(600);
    expect(read().slice(mutedMix)).not.toMatch(/Audio|ScreenSound/u);
    peer.stdin.write('listen\n');
    await wait('Listening', mutedMix);
    await wait('ScreenSound', mutedMix);
    await wait('Audio', mutedMix);
    const pauseMark = read().length;
    await pauseShare(page);
    await wait('Screen paused', pauseMark);
    await verifySilence('ScreenSound', 'Audio');
    const resumeMark = read().length;
    await resumeShare(page);
    await Promise.all([
      wait('Watching screen', resumeMark),
      wait('Red frame', resumeMark),
      wait('ScreenSound', resumeMark),
    ]);
    // The new source takes over what is watched, so the peer does not watch again.
    expect(read()).not.toContain('Blue frame');
    const switchMark = read().length;
    await changeShare(page);
    await wait('Blue frame', switchMark);
    await wait('ScreenSound', read().length);
    expect(read().slice(switchMark)).not.toContain('Screen available');
    const other = await browser.newPage({ baseURL });
    try {
      const link = await invite(page, name);
      await start(other, 'Mara');
      await joinGroup(other, link);
      await joinCall(other, name);
      await installDisplay(other, 'lime');
      const secondMark = read().length;
      await share(other);
      await wait('Screen available', secondMark);
      peer.stdin.write('watch\n');
      await wait('Green frame 640x360');
      await wait('Blue frame 640x360', read().length);
      const saving = read().length;
      peer.stdin.write('save\n');
      await wait('Blue frame 320x180', saving);
      await wait('Measured 320x180', saving);
      const reduced = read().length;
      await wait('Green frame 640x360', reduced);
      await wait('Audio', reduced);
      await wait('ScreenSound', reduced);
      const automatic = read().length;
      peer.stdin.write('auto\n');
      await wait('Blue frame 640x360', automatic);
      await wait('Measured 640x360', automatic);
      const retire = read().length;
      peer.stdin.write('unwatch\n');
      await wait('Screen available', retire);
      const alone = read().length;
      await wait('Green frame', alone);
      await wait('Audio', alone);
      expect(read().slice(alone)).not.toContain('Blue frame');
      await verifySilence('ScreenSound', 'Audio');
      await leaveCall(other);
      await groupMenu(other, name, 'Leave group');
      await confirm(other, 'Leave group');
      await expect(groupTile(other, name)).toHaveCount(0);
    } finally {
      await other.close();
    }
    const stopMark = read().length;
    await stopShare(page);
    await wait('Screen absent', stopMark);
    await wait('Audio', read().length);
    expect(read()).not.toContain('Recovering');
    const mutedAt = read().length;
    await open(page);
    await mic(page).click();
    await wait('RemoteMic Silent', mutedAt);
    // Drain buffered playout and prove the muted browser sends no audible input.
    await page.waitForTimeout(500);
    const mutedPlaybackStart = read().length;
    await page.waitForTimeout(700);
    expect(read().slice(mutedPlaybackStart)).not.toContain('Audio');
    const reopenedAt = read().length;
    await unmute(page);
    await wait('RemoteMic Open', reopenedAt);
    await wait('Audio', read().length);
    const samples = () => read().split('Audio').length - 1;
    peer.stdin.write('quiet\n');
    await page.waitForTimeout(400);
    const before = samples();
    await page.waitForTimeout(900);
    expect(samples()).toBe(before);
    peer.stdin.write('restore\n');
    await expect.poll(samples).toBeGreaterThan(before);
    // A release that beats the async worker must not open a publisher.
    peer.stdin.write('tap\n');
    await wait('Muted');
    expect(read()).not.toContain('Publishing');
    expect(await receivedEnergy(page)).toBe(0);
    peer.stdin.write('hold\n');
    await wait('Publishing');
    if (process.env.CLARITY_VOICE_RELAY) {
      await wait('PublisherRelay');
      await wait('SubscriberRelay');
    }
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
    const talking = await receivedEnergy(page);
    if (tag) await withPickerApps(tag, () => nativeScreen('picker'));
    await nativeScreen('motion');
    await nativeScreen('sound');
    await nativeScreen('sound');
    await expect.poll(() => receivedEnergy(page)).toBeGreaterThan(talking);
    const remoteMuted = people(page).getByText('Muted', { exact: true });
    await expect(remoteMuted).toHaveCount(0);
    peer.stdin.write('release\n');
    await expect(remoteMuted).toHaveCount(1);
    const mutes = () => read().split('Muted').length - 1;
    await expect.poll(mutes).toBe(2);
    // Allow jitter buffer playout before measuring a quiet interval.
    await page.waitForTimeout(500);
    const quiet = await receivedEnergy(page);
    await page.waitForTimeout(500);
    expect(await receivedEnergy(page)).toBeLessThanOrEqual(quiet + 0.00001);
    peer.stdin.write('speak\n');
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(quiet + 0.0001);
    peer.stdin.write('mute\n');
    await expect.poll(mutes).toBe(3);
    const manual = await receivedEnergy(page);
    peer.stdin.write('hold\n');
    await expect.poll(() => receivedEnergy(page)).toBeGreaterThan(manual + 0.0001);
    const deafenWhilePublishing = read().length;
    peer.stdin.write('deafen\n');
    await wait('Deafened', deafenWhilePublishing);
    const deafened = samples();
    await page.waitForTimeout(900);
    expect(samples()).toBe(deafened);
    const baseline = await receivedEnergy(page);
    peer.stdin.write('listen\n');
    await wait('Listening', deafenWhilePublishing);
    await expect.poll(samples).toBeGreaterThan(deafened);
    expect(await receivedEnergy(page)).toBeLessThanOrEqual(baseline + 0.00001);
    peer.stdin.write('speak\n');
    await expect.poll(() => receivedEnergy(page)).toBeGreaterThan(baseline + 0.0001);
    // The key from the pre-deafen publication cannot silence a later one.
    peer.stdin.write('release\n');
    const stillLive = await receivedEnergy(page);
    await expect.poll(() => receivedEnergy(page)).toBeGreaterThan(stillLive + 0.0001);
    expect(mutes()).toBe(3);

    // Cut both signaling sockets while publishing. Only a fresh signal
    // after this cut can satisfy the reconnect and receive assertions.
    peer.stdin.write('quiet\n');
    const firstLoss = read().length;
    peer.stdin.write('disconnect\n');
    await wait('Recovering', firstLoss);
    await wait('Connected', firstLoss);
    if (process.env.CLARITY_VOICE_RELAY) await wait('SubscriberRelay', firstLoss);
    const mutedPlayback = read().length;
    await page.waitForTimeout(900);
    expect(read().slice(mutedPlayback)).not.toContain('Audio');
    peer.stdin.write('restore\n');
    await wait('Audio', read().length);
    const recovered = await receivedEnergy(page);
    await page.waitForTimeout(900);
    expect(await receivedEnergy(page)).toBeLessThanOrEqual(recovered + 0.00001);
    expect(read().slice(firstLoss)).not.toContain('Publishing');

    const deafenAgain = read().length;
    peer.stdin.write('deafen\n');
    await wait('Deafened', deafenAgain);
    const secondLoss = read().length;
    peer.stdin.write('disconnect\n');
    await wait('Recovering', secondLoss);
    await wait('RestoredDeafened', secondLoss);
    await page.waitForTimeout(900);
    expect(read().slice(secondLoss)).not.toContain('Audio');
    // Switch while deafened. A fresh browser publication must not be
    // audible until the native participant explicitly restores listening.
    const deafSwitch = read().length;
    peer.stdin.write('Study\n');
    await wait('RestoredDeafened', deafSwitch);
    await expect(others(page)).toHaveCount(0);
    await expect(inCall(page)).toBeVisible({ timeout: 12_000 });
    await joinCall(page, name, 'Study');
    await expect(others(page)).toHaveCount(1, { timeout: 12_000 });
    await unmute(page);
    await expect.poll(() => liveMics(page)).toBe(1);
    await page.waitForTimeout(900);
    expect(read().slice(deafSwitch)).not.toContain('Audio');
    const resume = read().length;
    peer.stdin.write('listen\n');
    await wait('Listening', resume);
    await wait('Audio', resume);
    expect(read().slice(secondLoss)).not.toContain('Publishing');

    // Restore a live publisher before the ban so removal still exercises
    // active media and authorization together.
    const beforeRestart = await receivedEnergy(page);
    const restart = read().length;
    peer.stdin.write('speak\n');
    await wait('Publishing', restart);
    if (process.env.CLARITY_VOICE_RELAY) {
      await wait('PublisherRelay', restart);
      await wait('SubscriberRelay', secondLoss);
    }
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(beforeRestart + 0.0001);
    await switchAndRemove(page, name, native, 'Study', process.env.CLARITY_VOICE_SWITCH_STRESS === '1' ? 9 : 3);
  } finally {
    close();
  }
});

test('direct chat needs consent, survives offline delivery and closes on either block', async ({ page, browser, baseURL }) => {
  test.setTimeout(45_000);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  const invitation = await invite(page, name);
  const friend = await browser.newPage({ baseURL });
  const request = (user: Page, person: string) => user.getByRole('region', { name: 'Message request, ' + person, exact: true });
  const sender = page.getByRole('region', { name: 'Messages with Mara', exact: true });
  const recipient = friend.getByRole('region', { name: 'Messages with Rowan', exact: true });
  const ended = friend.getByRole('region', { name: 'Ended conversation with Rowan', exact: true });
  const archive = friend.getByRole('region', { name: 'Archived messages with Rowan', exact: true });
  /** Asks from the member list beside a channel. */
  const ask = async () => {
    await groupTile(page, name).click();
    await page.getByRole('complementary', { name: 'Members' }).getByRole('button', { name: 'Mara', exact: true }).click();
    await page.getByRole('dialog', { name: 'Mara', exact: true }).getByRole('button', { name: 'Message', exact: true }).click();
    await expect(request(page, 'Mara').getByText('Waiting for Mara to accept')).toBeVisible();
  };
  /** The row on Home whose state says so. */
  const row = (state: RegExp) => expect(directRows(friend).filter({ hasText: 'Rowan' })).toHaveAccessibleDescription(state);
  try {
    await start(friend, 'Mara');
    await joinGroup(friend, invitation);
    await ask();
    await goHome(friend);
    await row(/Message request/);
    // The whole question, also on a small phone with large text, where it needs a second line.
    await friend.setViewportSize({ width: 320, height: 640 });
    const question = friend.getByRole('main').getByRole('button', { name: 'Rowan wants to message you', exact: true });
    expect(await question.evaluate(node => {
      document.documentElement.style.fontSize = '24px';
      const hidden = node.scrollHeight - node.clientHeight;
      document.documentElement.style.fontSize = '';
      return hidden;
    })).toBeLessThanOrEqual(1);
    await friend.setViewportSize({ width: 1280, height: 720 });
    await directRows(friend).click();
    const accept = request(friend, 'Rowan').getByRole('button', { name: 'Accept', exact: true });
    await expect(accept).toBeVisible();
    await conversationMenu(request(friend, 'Rowan'), 'Block');
    await confirm(friend, 'Cancel');
    await expect(accept).toBeVisible();
    for (const [user, person] of [[page, 'Mara'], [friend, 'Rowan']] as const) {
      await expect(request(user, person).getByRole('textbox')).toHaveCount(0);
    }
    await request(friend, 'Rowan').getByRole('button', { name: 'Decline', exact: true }).click();
    await expect(directRows(friend)).toHaveCount(0);
    await ask();
    await goHome(friend);
    await directRows(friend).click();
    await accept.click();
    await expect(composer(recipient)).toBeVisible();
    await recipient.getByRole('button', { name: 'Notifications', exact: true }).click();
    await friend.getByRole('menuitemradio', { name: 'Mentions only' }).click();
    await recipient.getByRole('button', { name: 'Notifications', exact: true }).click();
    await expect(friend.getByRole('menuitemradio', { name: 'Mentions only' })).toBeChecked();
    await friend.goto('about:blank');
    await sender.getByLabel('Choose a file').setInputFiles({
      name: 'private.txt', mimeType: 'text/plain', buffer: Buffer.from('Never sent'),
    });
    await expect(sender.getByText('You both, and whoever runs the server, can open the file for 7 days.')).toBeVisible();
    await sender.getByRole('button', { name: 'Remove file' }).click();
    const text = 'Just us ' + randomUUID();
    await composer(sender).fill(text + ' ');
    await mention(sender, 'Mara');
    await expect(composer(sender)).toHaveValue(text + ' @Mara ');
    // An emoji goes again like typed text does, and only what is left is sent.
    for (const key of ['ControlOrMeta+z', 'Backspace']) {
      await sender.getByRole('button', { name: 'Add an emoji' }).click();
      const panel = page.getByRole('dialog', { name: 'Emoji' });
      await panel.getByRole('searchbox').fill('party popper');
      await panel.getByRole('button', { name: 'Party popper' }).click();
      await expect(composer(sender)).toHaveValue(text + ' @Mara \u{1f389}');
      await composer(sender).press(key);
      await expect(composer(sender)).toHaveValue(text + ' @Mara ');
    }
    await sendButton(sender).click();
    await expect(messageWith(sender, text).locator('.message__text')).toHaveText(text + ' @Mara');
    await friend.goto('/');
    await row(/1 mention/);
    const unread = friend.getByRole('region', { name: 'Unread', exact: true });
    await expect(unread.getByRole('button')).toHaveCount(1);
    await expect(unread).not.toContainText(text);
    const settings = friend.getByRole('group', { name: 'You' }).getByRole('button', { name: 'Settings' });
    await settings.click();
    await friend.getByRole('link', { name: 'Notifications', exact: true }).click();
    const preference = friend.getByRole('combobox', { name: 'Rowan', exact: true });
    await expect(preference).toHaveValue('mentions');
    await preference.selectOption('muted');
    await expect(preference).toHaveValue('muted');
    await goHome(friend);
    await expect(unread).toHaveCount(0);
    // It still counts beside its bell.
    await row(/Muted, 1 unread, 1 mention$/);
    await directRows(friend).click();
    await expect(messageWith(recipient, text)).toBeVisible();
    await expect(messageWith(recipient, text).getByText('Mentioned you')).toBeVisible();
    await conversationMenu(recipient, 'Block');
    await confirm(friend, 'Block Rowan');
    await expect(friend.getByText(text)).toHaveCount(0);
    await expect(directRows(friend)).toHaveCount(0);
    await expect(page.getByText(text)).toHaveCount(0);
    await groupTile(page, name).click();
    await expect(composer(messages(page))).toBeVisible();
    await page.reload();
    await expect(messages(page)).toBeVisible();
    await goHome(page);
    await expect(directRows(page)).toHaveCount(0);
    await settings.click();
    await friend.getByRole('link', { name: 'Privacy', exact: true }).click();
    await friend.getByRole('button', { name: 'Unblock Rowan', exact: true }).click();
    await confirm(friend, 'Unblock');
    await expect(friend.getByText('You haven’t blocked anyone.')).toBeVisible();
    await directRows(page).click();
    await expect(messageWith(sender, text)).toBeVisible();
    await goHome(friend);
    await directRows(friend).click();
    await expect(messageWith(recipient, text)).toBeVisible();
    await composer(recipient).fill('private unfinished draft');
    await conversationMenu(sender, 'End conversation');
    await confirm(page, 'End conversation');
    await expect(page.getByText(text)).toHaveCount(0);
    await expect(ended.getByRole('button', { name: 'Read messages' })).toBeVisible();
    await expect(ended.getByRole('textbox')).toHaveCount(0);
    await expect(friend.getByText(text)).toHaveCount(0);
    await ended.getByRole('button', { name: 'Read messages' }).click();
    await expect(messageWith(archive, text)).toBeVisible();
    await expect(archive.getByRole('textbox')).toHaveCount(0);
    await expect(archive.getByRole('button', { name: 'Notifications', exact: true })).toHaveCount(0);
    await ask();
    await goHome(friend);
    await expect(directRows(friend)).toHaveCount(2);
    await directRows(friend).first().click();
    await accept.click();
    await expect(composer(recipient)).toHaveValue('');
    await expect(friend.getByText(text)).toHaveCount(0);
    await expect(recipient.getByText('This is the start of your messages with Rowan.')).toBeVisible();
    await directRows(friend).last().click();
    await ended.getByRole('button', { name: 'Erase', exact: true }).click();
    await confirm(friend, 'Erase messages');
    await expect(directRows(friend)).toHaveCount(1);
    await friend.reload();
    await goHome(friend);
    await expect(directRows(friend)).toHaveCount(1);
    await directRows(friend).click();
    await expect(composer(recipient)).toBeVisible();
  } finally {
    await friend.close();
  }
});

test('touch viewer searches chat, joins voice and recovers playback after backgrounding', async ({ page, baseURL }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  test.setTimeout(80_000);
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await createGroup(page, name);
  await addChannel(page, name, 'planning');
  const link = await invite(page, name);
  // The headless shell's fake permission UI can grant capture even when
  // Permissions.query reports denial. Use a synthetic device without that UI.
  const browser = await chromium.launch({ channel: 'chromium', args: [
    '--use-fake-device-for-media-stream', '--mute-audio', '--autoplay-policy=no-user-gesture-required',
    // The lab SFU advertises only loopback, including after a permission change.
    '--allow-loopback-in-peer-connection',
    ...(process.env.CLARITY_TEST_WAVE ? ['--use-file-for-fake-audio-capture=' + process.env.CLARITY_TEST_WAVE] : []),
  ] });
  try {
    const phone = await browser.newPage({ baseURL, isMobile: true, hasTouch: true, viewport: { width: 360, height: 800 } });
    const microphone = async (state: 'denied' | 'granted') => {
      await phone.context().clearPermissions();
      await phone.context().grantPermissions(state === 'granted' ? ['microphone'] : [], { origin: new URL(phone.url()).origin });
      await expect.poll(() => phone.evaluate(async () =>
        (await navigator.permissions.query({ name: 'microphone' })).state)).toBe(state);
    };
    await observeVoice(phone);
    await observeSignaling(phone);
    await phone.addInitScript(() => {
      Object.defineProperty(navigator.mediaDevices, 'getDisplayMedia', { value: undefined });
      Object.defineProperty(HTMLMediaElement.prototype, 'setSinkId', { value: undefined });
    });
    await start(phone, 'Mara');
    const requests = await phone.evaluateHandle(() => {
      const devices = navigator.mediaDevices;
      const capture = devices.getUserMedia.bind(devices);
      const counts = { attempts: 0, denials: 0 };
      devices.getUserMedia = async constraints => {
        counts.attempts++;
        try {
          return await capture(constraints);
        } catch (error) {
          if (error instanceof DOMException && error.name === 'NotAllowedError') counts.denials++;
          throw error;
        }
      };
      return counts;
    });
    await tabs(phone).getByRole('button', { name: 'Groups' }).tap();
    await joinGroup(phone, link);
    const { sinks } = await observeSinks(phone);
    await phone.evaluate(() => {
      Object.defineProperty(document, 'hasFocus', { configurable: true, value: () => false });
    });
    await channelRow(page, name, 'general').click();
    const chat = messages(page);
    // Suspend only this renderer's JavaScript while the other device posts.
    // Playwright keeps foreground pages active even during simulated tab changes.
    const lifecycle = await phone.context().newCDPSession(phone);
    try {
      await lifecycle.send('Debugger.enable');
      const paused = new Promise<void>(resolve => lifecycle.once('Debugger.paused', () => resolve()));
      await lifecycle.send('Debugger.pause');
      await paused;
      await say(chat, 'Game starts at seven');
      await expect(messageWith(chat, 'Game starts at seven')).toBeVisible();
      await lifecycle.send('Debugger.resume');
    } finally {
      await lifecycle.detach();
    }
    const history = messages(phone);
    await expect(messageWith(history, 'Game starts at seven')).toBeVisible({ timeout: 12_000 });
    const unread = history.getByRole('separator', { name: 'New messages' });
    await expect(unread).toBeVisible();
    const zoom = await phone.context().newCDPSession(phone);
    try {
      const marker = history.locator('.history__boundary');
      // The conversation fills the screen without a scrollable page above it.
      // Zoom past the marker at its actual layout position.
      const scale = await marker.evaluate(node => innerHeight / (node.getBoundingClientRect().top - 32));
      await zoom.send('Emulation.setPageScaleFactor', { pageScaleFactor: scale });
      await expect.poll(() => marker.evaluate(node => {
        const rect = node.getBoundingClientRect();
        const viewport = window.visualViewport!;
        return rect.top > viewport.offsetTop + viewport.height && rect.bottom < innerHeight &&
          document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2) === node;
      })).toBe(true);
      await phone.evaluate(() => {
        Reflect.deleteProperty(document, 'hasFocus');
        window.dispatchEvent(new Event('focus'));
      });
      await expect(marker).toHaveCount(1);
      await zoom.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1 });
      // The line stays where the new messages begin, for whoever reads them now.
      await expect(marker).toHaveCount(0);
      await expect(unread).toBeVisible();
    } finally {
      await zoom.detach();
    }
    await history.getByRole('button', { name: 'Search messages' }).tap();
    const field = history.getByRole('searchbox', { name: 'Search messages' });
    await field.fill('starts');
    await field.press('Enter');
    const results = history.getByText('Results for “starts”');
    await expect(results).toBeVisible();
    await expect(messageWith(history, 'Game starts at seven')).toBeVisible();
    await joinCall(page, name);
    await microphone('denied');
    const back = phone.getByRole('button', { name: 'Back', exact: true });
    await back.tap();
    await expect(channelRow(phone, name, 'general')).toBeVisible();
    await expect(sidebar(phone, name).getByText(/unread$/u)).toHaveCount(0);
    await channelRow(phone, name, 'Lounge').tap();
    const controls = callView(phone).getByRole('group', { name: 'Call controls' });
    const speak = micIn(controls);
    const isMuted = () => muted(phone, speak);
    await expect(speak).toBeVisible({ timeout: 12_000 });
    await isMuted();
    await back.tap();
    await channelRow(phone, name, 'general').tap();
    await expect(results).toBeInViewport();
    for (const action of ['Leave call', 'Unmute', 'Deafen']) {
      await expect(callPanel(phone).getByRole('button', { name: action, exact: true })).toBeInViewport({ ratio: 1 });
    }
    expect(await liveMics(phone)).toBe(0);
    await expect(phone.getByRole('button', { name: 'Share screen' })).toHaveCount(0);
    const settings = await audioSettings(phone);
    await expect(phone.getByRole('button', { name: 'Share screen' })).toHaveCount(0);
    await expect(settings.getByText('This browser uses the speakers of your system.')).toBeVisible();
    await closeDialog(settings);
    await unmute(page);
    await expect.poll(() => receivedEnergy(phone), { timeout: 10_000 }).toBeGreaterThan(0);
    expect(await requests.jsonValue()).toEqual({ attempts: 0, denials: 0 });
    await speak.tap();
    await expect(callView(phone).getByText(/^Your browser blocks the microphone\./)).toBeVisible();
    expect(await requests.jsonValue()).toEqual({ attempts: 1, denials: 1 });
    const listening = await recoveryCounts(phone);
    expect(listening.captures).toBe(0);
    const whileDenied = await receivedEnergy(phone);
    await expect.poll(() => receivedEnergy(phone)).toBeGreaterThan(whileDenied);
    expect(await receivedEnergy(page)).toBe(0);
    await microphone('granted');
    await isMuted();
    expect(await recoveryCounts(phone)).toEqual(listening);
    expect(await requests.jsonValue()).toEqual({ attempts: 1, denials: 1 });
    await installDisplay(page, 'red');
    await share(page, { sound: true });
    const presenter = await watchNewShare(phone);
    await decodedScreen(phone, presenter, 0);
    for (const channel of ['planning', 'general']) {
      await channelRow(page, name, channel).click();
      await expect(messages(page, channel)).toBeInViewport();
      for (const action of ['Mute', 'Deafen', 'Leave call', 'Stop sharing']) {
        await expect(callPanel(page).getByRole('button', { name: action, exact: true })).toBeInViewport({ ratio: 1 });
      }
      await decodedScreen(phone, presenter, 0);
    }
    const video = phone.locator('video[aria-label^="Screen from"]');
    // All of the picture is in view, as large as its shape allows between the
    // header and the controls.
    const fits = async (least: number) => {
      await expect.poll(() => video.evaluate((v, least) => {
        const picture = v.getBoundingClientRect();
        const stage = v.closest('.call__stage')!.getBoundingClientRect();
        return picture.left >= stage.left && picture.right <= stage.right && picture.top >= stage.top && picture.bottom <= stage.bottom &&
          (picture.width >= stage.width - 1 || picture.height >= stage.height - 1) && picture.width >= innerWidth * least;
      }, least)).toBe(true);
      expect(await phone.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(phone.viewportSize()!.width);
    };
    await fits(1);
    await phone.setViewportSize({ width: 800, height: 360 });
    await fits(0.5);
    const full = () => phone.evaluate(() => document.fullscreenElement?.getAttribute('aria-label') ?? '');
    await (await screenTool(phone, presenter, 'Full screen')).tap();
    await expect.poll(full).toBe('Screen of ' + presenter);
    expect(await video.evaluate(v => v.getBoundingClientRect().width)).toBeGreaterThanOrEqual(780);
    await decodedScreen(phone, presenter, 0);
    const shrink = await screenTool(phone, presenter, 'Leave full screen');
    await expect(shrink).toBeInViewport();
    await shrink.tap();
    await expect.poll(full).toBe('');
    await decodedScreen(phone, presenter, 0);
    await phone.setViewportSize({ width: 360, height: 800 });
    await phone.evaluate(() => {
      const devices = navigator.mediaDevices;
      const get = devices.getUserMedia.bind(devices);
      devices.getUserMedia = async constraints => {
        devices.getUserMedia = get;
        await new Promise<void>(resolve => window.addEventListener('grant-test', () => resolve(), { once: true }));
        return get(constraints);
      };
    });
    await speak.tap();
    await expect(controls.getByRole('button', { name: 'Cancel opening the microphone' })).toBeVisible();
    await phone.evaluate(() => {
      Object.defineProperty(document, 'hidden', { configurable: true, value: true });
      document.dispatchEvent(new Event('visibilitychange'));
      window.dispatchEvent(new Event('grant-test'));
    });
    await isMuted();
    await expect.poll(() => recoveryCounts(phone).then(count => count.captures)).toBe(1);
    await expect.poll(() => liveMics(phone)).toBe(0);
    const playing = () => sinks.evaluate(elements =>
      elements.filter(el => el.srcObject && !el.paused && !el.muted).length);
    await expect.poll(playing).toBe(2);
    const healthy = await sinks.evaluateHandle(elements => {
      const [speaker, other] = elements.filter(element => element.srcObject && !element.muted && !element.paused);
      if (!speaker || !other) throw Error('Expected playing microphone and screen audio');
      const original = other.play.bind(other);
      const stats = { restarts: 0 };
      other.play = () => {
        stats.restarts++;
        return original();
      };
      speaker.pause();
      const play = speaker.play.bind(speaker);
      speaker.play = () => {
        speaker.play = play;
        return Promise.reject(new DOMException('Gesture required', 'NotAllowedError'));
      };
      return stats;
    });
    await video.evaluate((v: HTMLVideoElement) => {
      v.pause();
      Reflect.deleteProperty(document, 'hidden');
      document.dispatchEvent(new Event('visibilitychange'));
    });
    const retry = callView(phone).getByRole('button', { name: 'Turn on sound' });
    await expect(retry).toBeVisible();
    expect(await playing()).toBe(1);
    await retry.tap();
    await expect.poll(playing).toBe(2);
    expect(await healthy.evaluate(stats => stats.restarts)).toBe(0);
    await healthy.dispose();
    await decodedScreen(phone, presenter, 0);
    const input = settings.getByRole('combobox', { name: 'Microphone', exact: true });
    await audioSettings(phone);
    await input.selectOption({ index: 1 });
    await closeDialog(settings);
    await speak.tap();
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
    const restoreInputs = await phone.evaluateHandle(() => {
      const devices = navigator.mediaDevices;
      const enumerate = devices.enumerateDevices.bind(devices);
      devices.enumerateDevices = async () => (await enumerate()).filter(d => d.kind !== 'audioinput');
      devices.dispatchEvent(new Event('devicechange'));
      return () => {
        devices.enumerateDevices = enumerate;
        devices.dispatchEvent(new Event('devicechange'));
      };
    });
    await expect.poll(() => liveMics(phone)).toBe(0);
    await audioSettings(phone);
    await expect(input.locator('option:checked')).toHaveText('Not connected');
    await input.selectOption({ value: '' });
    await expect(input.locator('option:checked')).toHaveText('System default');
    await closeDialog(settings);
    await restoreInputs.evaluate(restore => restore());
    await restoreInputs.dispose();
    expect(await liveMics(phone)).toBe(0);
    await speak.tap();
    await expect.poll(() => liveMics(phone)).toBe(1);
    await microphone('denied');
    await expect.poll(() => liveMics(phone)).toBe(0);
    await isMuted();
    const revoked = await recoveryCounts(phone);
    const stopped = await requests.jsonValue();
    await microphone('granted');
    const beforeRestore = await receivedEnergy(phone);
    await expect.poll(() => receivedEnergy(phone)).toBeGreaterThan(beforeRestore);
    expect(await recoveryCounts(phone)).toEqual(revoked);
    expect(await requests.jsonValue()).toEqual(stopped);
    const previousSpeech = await receivedEnergy(page);
    await speak.tap();
    await expect.poll(() => liveMics(phone)).toBe(1);
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(previousSpeech);
    await (await screenTool(phone, presenter, 'Full screen')).tap();
    await expect.poll(full).toBe('Screen of ' + presenter);
    const before = await dropSignaling(phone, true);
    await expect.poll(() => liveMics(phone)).toBe(0);
    await expect.poll(full).toBe('');
    await expect.poll(async () => (await recoveryCounts(phone)).peers, { timeout: 20_000 }).toBeGreaterThan(before.peers);
    await expect(speak).toBeVisible({ timeout: 12_000 });
    await isMuted();
    expect((await recoveryCounts(phone)).captures).toBe(before.captures);
    await expect(video).toHaveCount(0);
    await pushToTalk(phone, true);
    // The call was opened from the conversation. There, it stays on top with
    // its talk button.
    await back.tap();
    await expect(composer(history)).toBeVisible();
    const hold = callPanel(phone).getByRole('button', { name: 'Hold to talk' });
    const other = deafen(phone);
    await other.focus();
    await phone.keyboard.down('v');
    await expect.poll(() => liveMics(phone)).toBe(1);
    await composer(history).focus();
    await expect.poll(() => liveMics(phone)).toBe(0);
    const released = await recoveryCounts(phone);
    await other.focus();
    await phone.keyboard.down('v'); // repeat while still physically held
    await phone.keyboard.up('v');
    await other.evaluate(el => el.addEventListener('keyup', event => event.stopPropagation(), { once: true }));
    await phone.keyboard.down('v');
    await expect.poll(() => liveMics(phone)).toBe(1);
    await phone.keyboard.up('v');
    await expect.poll(() => liveMics(phone)).toBe(0);
    expect((await recoveryCounts(phone)).captures).toBe(released.captures + 1);
    await hold.focus();
    await phone.keyboard.down('Space');
    await expect.poll(() => liveMics(phone)).toBe(1);
    await phone.keyboard.up('Space');
    await expect.poll(() => liveMics(phone)).toBe(0);
    const point = await hold.evaluate(button => {
      const box = button.getBoundingClientRect();
      return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
    });
    const finger = await phone.context().newCDPSession(phone);
    try {
      await finger.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] });
      await expect.poll(() => liveMics(phone)).toBe(1);
      const held = await recoveryCounts(phone);
      await phone.keyboard.down('v');
      await finger.send('Input.dispatchTouchEvent', { type: 'touchCancel', touchPoints: [] });
      await expect.poll(() => liveMics(phone)).toBe(0);
      await phone.keyboard.down('v');
      await phone.keyboard.up('v');
      expect((await recoveryCounts(phone)).captures).toBe(held.captures);
    } finally {
      await finger.detach();
    }
    await callPanel(phone).getByRole('button', { name: 'Leave call' }).tap();
    await expect.poll(() => liveMics(phone)).toBe(0);
    await expect(video).toHaveCount(0);
  } finally {
    await browser.close();
  }
});
