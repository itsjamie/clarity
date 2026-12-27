import { expect, type Locator, type Page } from '@playwright/test';

// What the group tests do again and again, in the words of the current
// screens. A label that changes is changed here once.

/** Goes through the first run. Others in a group see this name. */
export async function start(page: Page, name = 'Friend') {
  await page.goto('/onboarding');
  await page.getByLabel('Your name').fill(name);
  await page.getByRole('button', { name: 'Continue' }).click();
  await page.getByRole('button', { name: 'Go to Home' }).click();
  await expect(page).toHaveURL('/');
}

/** Starts the profile that may create groups on this server. */
export async function openCreator(page: Page) {
  await start(page, 'Rowan');
  await page.evaluate(async (jwk: JsonWebKey) => {
    const privateKey = await crypto.subtle.importKey('jwk', jwk, 'Ed25519', false, ['sign']);
    const publicKeyRaw = Uint8Array.from(atob(jwk.x!.replaceAll('-', '+').replaceAll('_', '/')), c => c.charCodeAt(0)).buffer;
    const open = indexedDB.open('clarity-identity');
    await new Promise<void>((resolve, reject) => {
      open.onsuccess = () => {
        const db = open.result;
        const tx = db.transaction('identity', 'readwrite');
        tx.objectStore('identity').put({ privateKey, publicKeyRaw, createdAt: Date.now() }, 'local');
        tx.oncomplete = () => { db.close(); resolve(); };
        tx.onabort = () => reject(new Error('Identity write aborted', { cause: tx.error }));
      };
      open.onerror = () => reject(new Error('Identity database unavailable', { cause: open.error }));
    });
  }, JSON.parse(process.env.CLARITY_TEST_GROUP_KEY!));
  await page.goto('/groups');
}

/** What coming back to the tab does. The app asks the server for everything
 * that changed on screen. */
export function comeBack(page: Page) {
  return page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); });
}

// Groups

const rail = (page: Page) => page.getByRole('navigation', { name: 'Main navigation' });

/** The first level of a phone. */
export const tabs = (page: Page) => page.getByRole('navigation', { name: 'Tabs' });

/** A group in the rail, which a phone shows beside the channels of a group. */
export const groupTile = (page: Page, group: string) => rail(page).getByRole('button', { name: group, exact: true });

/** The channels of a group, with the menu of the group above them. */
export const sidebar = (page: Page, group: string) => page.getByRole('navigation', { name: group, exact: true });

export const channelRow = (page: Page, group: string, channel: string) =>
  sidebar(page, group).getByRole('button', { name: channel, exact: true });

export async function goHome(page: Page) {
  await rail(page).getByRole('link', { name: 'Home', exact: true }).click();
  await expect(page).toHaveURL('/');
  // The URL can change while the previous page still handles shortcuts.
  await expect(page.getByRole('heading', { name: 'Home', level: 1, exact: true })).toBeVisible();
}

/** Opens the page with both ways into a group. Without a group, the app does
 * that by itself, at any moment after it knows. */
export async function openAddGroup(page: Page) {
  const heading = page.getByRole('heading', { name: 'Add a group' });
  const button = rail(page).getByRole('button', { name: 'Add a group' });
  const either = heading.or(button).first();
  await expect(async () => {
    // A phone has the rail on one of its tabs.
    if (!await either.isVisible()) await tabs(page).getByRole('button', { name: 'Groups' }).click({ timeout: 1000 });
    await expect(either).toBeVisible({ timeout: 2000 });
    if (!await heading.isVisible()) await button.click({ timeout: 1000 });
    await expect(heading).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 12_000 });
}

/** Makes a group, which opens its first channel. */
export async function createGroup(page: Page, name: string) {
  await openAddGroup(page);
  await page.getByLabel('Group name', { exact: true }).fill(name);
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(messages(page)).toBeVisible();
}

/** An invitation that was pasted into the app, before it is accepted. */
export const invitationReview = (page: Page) => page.getByRole('region', { name: 'Invitation', exact: true });

/** Uses an invitation, which opens the first channel of the group. Its members
 * see you, unless you ask to stay hidden. */
export async function joinGroup(page: Page, link: string, { hidden = false, channel = 'general' } = {}) {
  await openAddGroup(page);
  await page.getByLabel('Invitation link or code', { exact: true }).fill(link);
  await page.getByRole('button', { name: 'Continue', exact: true }).click();
  const review = invitationReview(page);
  if (hidden) await review.getByRole('switch', { name: 'Show when I’m online or in a call' }).setChecked(false);
  await review.getByRole('button', { name: 'Join group', exact: true }).click();
  await expect(messages(page, channel)).toBeVisible({ timeout: 12_000 });
}

/** Shows the channels of a group. */
export async function showGroup(page: Page, group: string) {
  if (!await sidebar(page, group).isVisible()) await groupTile(page, group).click();
  await expect(sidebar(page, group)).toBeVisible();
}

/** Chooses something from the menu of a group. */
export async function groupMenu(page: Page, group: string, item: string) {
  await showGroup(page, group);
  await sidebar(page, group).getByRole('button', { name: group, exact: true }).click();
  await page.getByRole('menuitem', { name: item, exact: true }).click();
}

/** The link of a new invitation, where it shows once. */
export const invitationLink = (page: Page | Locator) => page.getByRole('group', { name: 'Invitation link' }).locator('code');

/** The code at the end of a link, for a peer that is no app. */
export const codeOf = (link: string) => link.slice(link.indexOf('#') + 1);

/** Makes an invitation, and returns its link. */
export async function invite(page: Page, group: string) {
  await groupMenu(page, group, 'Invite people');
  const dialog = page.getByRole('dialog', { name: 'Invite people' });
  await dialog.getByRole('button', { name: 'Create and copy' }).click();
  await expect(invitationLink(dialog)).toBeVisible({ timeout: 12_000 });
  const link = await invitationLink(dialog).innerText();
  await closeDialog(dialog);
  return link;
}

/** Adds a channel. A text channel opens at once. */
export async function addChannel(page: Page, group: string, name: string, kind: 'text' | 'voice' = 'text') {
  await sidebar(page, group).getByRole('button', { name: 'Add a ' + kind + ' channel' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add a channel' });
  await dialog.getByLabel('Channel name').fill(name);
  await dialog.getByRole('button', { name: 'Add channel' }).click();
  await expect(channelRow(page, group, name)).toBeVisible();
}

type Section = 'Overview' | 'Channels' | 'Members' | 'Invitations' | 'Banned';

/** Opens a section of the settings of a group. */
export async function groupSettings(page: Page, group: string, section: Section) {
  const sections = page.getByRole('navigation', { name: 'Settings of ' + group });
  if (!await sections.isVisible()) {
    await groupMenu(page, group, 'Group settings');
    // They come up where the menu was. A press there at once is the second one of someone who presses twice.
    await page.waitForTimeout(500);
  }
  await sections.getByRole('button', { name: section, exact: true }).click();
  await expect(page.getByRole('heading', { name: section, exact: true })).toBeVisible();
}

/** A line in the settings, by its title. */
export const settingsRow = (page: Page, title: string) =>
  page.locator('.ui-settings__row').filter({ has: page.getByText(title, { exact: true }) });

/** Opens the sheet that links one more device to this one, with its code. */
export async function showDeviceCode(page: Page) {
  if (!page.url().endsWith('/settings/devices')) await page.goto('/settings/devices');
  await page.getByRole('button', { name: 'Link a device', exact: true }).click();
  const sheet = page.getByRole('dialog', { name: 'Link a device', exact: true });
  const code = sheet.locator('code');
  await expect(code).toHaveText(/^[2-9A-Z]{5}-[2-9A-Z]{5}$/);
  return { sheet, code: await code.innerText() };
}

/** Uses the groups of the device that shows this code, from the settings. */
export async function useDeviceCode(page: Page, code: string) {
  await page.getByLabel('Code from the other device', { exact: true }).fill(code);
  await page.getByRole('button', { name: 'Link this device', exact: true }).click();
  await expect(page.getByText('Uses the groups of another device', { exact: true })).toBeVisible();
}

/** Presses the button of a question that asks before something happens. */
export async function confirm(page: Page, label: string) {
  const answer = page.getByRole('button', { name: label, exact: true });
  const question = page.getByRole('dialog').filter({ has: answer });
  await question.getByRole('button', { name: label, exact: true }).click();
  await expect(question).toHaveCount(0);
}

/** Opens the question before a ban. Returns what answers it. */
export async function askToBan(page: Page, group: string, person: string) {
  await groupSettings(page, group, 'Members');
  await page.getByRole('button', { name: 'Options for ' + person, exact: true }).click();
  await page.getByRole('menuitem', { name: 'Ban from group', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Ban ' + person, exact: true })).toBeVisible();
  return () => confirm(page, 'Ban ' + person);
}

/** Bans someone in the settings of a group. */
export const ban = async (page: Page, group: string, person: string) => (await askToBan(page, group, person))();

/** What stands in place of a group that someone else took away. */
export const goneGroup = (page: Page) => page.getByRole('alert').getByText('You’re no longer in this group', { exact: true });

// Conversations

/** A channel on screen. */
export const messages = (page: Page, channel = 'general') => page.getByRole('region', { name: 'Messages in ' + channel, exact: true });

export const composer = (chat: Locator) => chat.getByRole('textbox', { name: /^Message / });

export const sendButton = (chat: Locator) => chat.getByRole('button', { name: 'Send', exact: true });

export async function say(chat: Locator, text: string) {
  await composer(chat).fill(text);
  await sendButton(chat).click();
}

/** A message in the list, by its own text or its file. What it quotes from
 * another message does not count. */
export const messageWith = (chat: Locator, text: string | RegExp) =>
  chat.getByRole('article').filter({ has: chat.page().locator('.message__text, .attachment', { hasText: text }) });

/** The buttons of a message, which show while the pointer is on it. */
export async function messageTools(message: Locator) {
  await message.hover();
  return message.getByRole('group', { name: 'Message actions' });
}

/** Chooses something from the menu of a message. */
export async function messageMenu(message: Locator, item: string) {
  await (await messageTools(message)).getByRole('button', { name: 'More actions', exact: true }).click();
  await message.page().getByRole('menuitem', { name: item, exact: true }).click();
}

/** Chooses something from the menu of the whole conversation. */
export async function conversationMenu(chat: Locator, item: string) {
  await chat.getByRole('button', { name: 'More', exact: true }).click();
  await chat.page().getByRole('menuitem', { name: item, exact: true }).click();
}

/** Puts a mention at the end of what is written. */
export async function mention(chat: Locator, person: string | RegExp) {
  await composer(chat).press('End');
  await composer(chat).pressSequentially('@');
  await chat.getByRole('listbox', { name: 'Mention someone' }).getByRole('option', { name: person }).click();
}

/** People on Home that you have a request or a conversation with. */
export const directRows = (page: Page) =>
  page.getByRole('navigation', { name: 'Home', exact: true }).getByRole('group', { name: 'Direct messages' }).getByRole('button');

/** Reacts with any emoji, by its whole name. */
export async function react(message: Locator, emoji: string) {
  await (await messageTools(message)).getByRole('button', { name: 'Add reaction', exact: true }).click();
  const panel = message.page().getByRole('dialog', { name: 'Reactions' });
  await panel.getByRole('searchbox', { name: 'Search emoji' }).fill(emoji);
  await panel.getByRole('button', { name: emoji, exact: true }).click();
}

/** The reactions under a message. Each is named by its emoji, how many people
 * chose it, and who, such as "Red heart, 2: you and Mara". */
export const reactions = (message: Locator) => message.getByRole('list', { name: 'Reactions' }).getByRole('button', { name: /, \d+/ });

// Calls

/** The call in short, on every page of the app. A phone leaves it out where the
 * call itself is on screen. */
export const callPanel = (page: Page) => page.getByRole('region', { name: 'Current call' });

/** The call on screen. */
export const callView = (page: Page) => page.getByRole('region', { name: 'Call', exact: true });

/** Shows only while the call has sound. */
export const inCall = (page: Page) => callPanel(page).getByText('Connected', { exact: true });

/** Joins a call, or goes from another one to it. */
export async function joinCall(page: Page, group: string, channel = 'Lounge') {
  await showGroup(page, group);
  await channelRow(page, group, channel).click();
  await expect(callView(page).getByRole('heading', { name: channel, exact: true })).toBeVisible();
  await expect(inCall(page)).toBeVisible({ timeout: 15_000 });
}

/** Shows the call that goes on. */
export async function showCall(page: Page) {
  if (!await callView(page).isVisible()) await callPanel(page).getByRole('button', { name: /^Open the call in / }).click();
  await expect(callView(page)).toBeVisible();
}

export const leaveCall = (page: Page) => callPanel(page).getByRole('button', { name: 'Leave call' }).click();

/** The microphone button among other controls of the call. It says what a press does. */
export const micIn = (controls: Locator) => controls.getByRole('button', { name: /^(Mute|Unmute|Try the microphone again)$/ });

/** The buttons in the panel. A message above them can have one of the same name. */
const panelButtons = (page: Page) => callPanel(page).locator('.call-panel__actions');
export const mic = (page: Page) => micIn(panelButtons(page));
export const muted = (page: Page, button = mic(page)) => expect(button).toHaveAccessibleName(/^(Unmute|Try the microphone again)$/);
export const open = (page: Page) => expect(mic(page)).toHaveAccessibleName('Mute');

export async function unmute(page: Page) {
  await muted(page);
  await mic(page).click();
}

/** The button that turns off all sound, or back on. */
export const deafen = (page: Page) => panelButtons(page).getByRole('button', { name: /^(Deafen|Undeafen)$/ });

/** Everyone in the call on screen, you too. */
export const people = (page: Page) => callView(page).getByRole('list', { name: 'People in the call' }).getByRole('listitem');

/** Everyone else in the call. */
export const others = (page: Page) => people(page).filter({ hasNotText: '(you)' })
  .filter({ hasNot: page.getByRole('button', { name: / \(you\)/ }) });

/** The button that opens the card of someone in the call. While pictures need
 * all of the stage it says more than the name. */
const personIn = (page: Page, person: string) =>
  people(page).getByRole('button', { name: new RegExp('^' + person.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&') + '(?:,|$)') });

/** Opens the devices and the microphone test of the call. Nothing else can be
 * pressed until it closes. */
export async function audioSettings(page: Page) {
  await showCall(page);
  await callView(page).getByRole('group', { name: 'Call controls' }).getByRole('button', { name: 'Audio settings' }).click();
  return page.getByRole('dialog', { name: 'Audio settings' });
}

export async function closeDialog(dialog: Locator) {
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toHaveCount(0);
}

export async function pushToTalk(page: Page, on: boolean) {
  const dialog = await audioSettings(page);
  await dialog.getByRole('switch', { name: 'Push to talk' }).setChecked(on);
  await closeDialog(dialog);
}

/** Opens the card of someone in the call. It has what only you hear of them:
 * their volume, and whether they are muted for you. */
export async function soundOf(page: Page, person: string) {
  const card = page.getByRole('dialog', { name: person, exact: true });
  if (!await card.isVisible()) {
    await closePopups(page);
    await personIn(page, person).click();
  }
  return {
    volume: card.getByRole('slider', { name: 'Voice volume' }),
    mute: card.getByRole('switch', { name: 'Mute for me' }),
  };
}

// Shared screens

interface Choice { motion?: boolean; sound?: boolean }

async function chooseScreen(page: Page, title: string, { motion, sound }: Choice) {
  const dialog = page.getByRole('dialog', { name: title });
  if (motion !== undefined) await dialog.getByRole('radio', { name: motion ? 'Motion' : 'Text' }).check();
  if (sound !== undefined) await dialog.getByRole('switch', { name: 'Share sound' }).setChecked(sound);
  await dialog.getByRole('button', { name: 'Choose a screen' }).click();
  await expect(dialog).toHaveCount(0);
}

/** Shares a screen in the call. The test stands in for the browser's picker. */
export async function share(page: Page, choice: Choice = {}) {
  await callPanel(page).getByRole('button', { name: 'Share screen' }).click();
  await chooseScreen(page, 'Share your screen', choice);
}

/** Shares something else instead. Whoever watches goes on watching. */
export async function changeShare(page: Page, choice: Choice = {}) {
  await callView(page).getByRole('button', { name: 'Change source' }).click();
  await chooseScreen(page, 'Share something else', choice);
}

export const pauseShare = (page: Page) => callView(page).getByRole('button', { name: 'Pause', exact: true }).click();
export const resumeShare = (page: Page) => callView(page).getByRole('button', { name: 'Resume', exact: true }).click();
export const stopShare = (page: Page) => callPanel(page).getByRole('button', { name: 'Stop sharing' }).click();

/** Screens of others that you could watch. */
export const watchButtons = (page: Page) => callView(page).getByRole('button', { name: /^Watch / });

/** The video of a screen that you watch. */
export const screenFrom = (page: Page, person: string) => page.getByLabel('Screen from ' + person, { exact: true });

/** Watches the only screen that is on offer, and says whose it is. */
export async function watchNewShare(page: Page) {
  const button = watchButtons(page);
  await expect(button).toHaveCount(1, { timeout: 12_000 });
  const label = await button.getAttribute('aria-label') ?? '';
  await button.click();
  return label.slice('Watch '.length);
}

export const watchedScreen = (page: Page, person: string) => callView(page).getByRole('figure', { name: 'Screen of ' + person, exact: true });

/** A tool of a screen that you watch. They lie over the picture, and show while
 * the pointer moves over it. */
export async function screenTool(page: Page, person: string, tool: string) {
  await watchedScreen(page, person).hover();
  return watchedScreen(page, person).getByRole('button', { name: tool, exact: true });
}

/** Opens a small panel over a screen that you watch, unless it is open. */
async function screenPanel(page: Page, person: string, tool: string, title: string) {
  const panel = watchedScreen(page, person).getByRole('dialog', { name: title, exact: true });
  if (!await panel.isVisible()) {
    await closePopups(page);
    await (await screenTool(page, person, tool)).click();
  }
  return panel;
}

/** Opens the volume of a screen that you watch. */
export const screenVolume = async (page: Page, person: string) =>
  (await screenPanel(page, person, 'Volume', 'Volume of ' + person + '’s screen')).getByRole('slider', { name: 'Screen volume' });

export type ScreenQuality = 'auto' | 'saving';

/** Opens how a screen that you watch arrives: the choice, and what it measures. */
export const screenStats = (page: Page, person: string) => screenPanel(page, person, 'Picture quality', 'Picture quality');

export async function chooseQuality(page: Page, person: string, quality: ScreenQuality) {
  await (await screenStats(page, person)).getByRole('switch', { name: 'Save bandwidth' }).setChecked(quality === 'saving');
}

/** What the measurements say about a picture of this size, with so many
 * pictures a second. */
export const arriving = (size: string, fps = '\\d+') =>
  new RegExp('Picture' + size + 'Frame rate' + fps + ' fpsBitrate[\\d.]+ [KM]?bps', 'u');

/** Closes whatever small panel is open. It may lie over the next button. */
export async function closePopups(page: Page) {
  if (await page.locator('.ui-popup').count()) await page.keyboard.press('Escape');
}
