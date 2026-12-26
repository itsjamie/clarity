import {
  channelRow, closeDialog, codeOf, comeBack, confirm, createGroup, groupMenu, invitationLink, messages, messageWith, openCreator, say, showDeviceCode, showGroup,
  sidebar,
} from './groups-helper';
import { devices, expect, test, type Browser, type Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';

// The two links that people open on a phone, from the first tap to the groups.

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off' });

/** A phone that was never here. */
async function newPhone(browser: Browser, baseURL?: string) {
  const context = await browser.newContext({ ...devices['Pixel 7'], baseURL });
  const page = await context.newPage();
  const asked: string[] = [];
  // Opening the link is up to the browser, which keeps what follows the #.
  page.on('request', request => { if (!request.isNavigationRequest()) asked.push(request.url() + ' ' + JSON.stringify(request.headers())); });
  return { page, asked, close: () => context.close() };
}

const heading = (page: Page, name: string) => page.getByRole('heading', { name, exact: true });

/** Everything that this browser keeps and shows about where it is. */
const kept = (page: Page) => page.evaluate(() =>
  JSON.stringify([{ ...localStorage }, { ...sessionStorage }, history.state, location.href, document.title]));

/** Nothing sticks out at the side, where a phone would let the page slide. */
const fits = (page: Page) => expect.poll(() => page.evaluate(() =>
  document.documentElement.scrollWidth <= document.documentElement.clientWidth)).toBe(true);

test('a new friend joins from a link on a phone', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  await groupMenu(page, group, 'Invite people');
  const dialog = page.getByRole('dialog', { name: 'Invite people' });
  // Enter does what the button beside the choice does.
  await dialog.getByRole('radio', { name: '1 hour' }).check();
  await dialog.getByRole('radio', { name: '1 hour' }).press('Enter');
  const link = await invitationLink(dialog).innerText();
  expect(link).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/join#[0-9a-f]{32}$/);
  await expect(dialog.getByText('Works once, for one person, until')).toBeVisible();
  await closeDialog(dialog);

  const phone = await newPhone(browser, baseURL);
  const late = await newPhone(browser, baseURL);
  const friend = phone.page;
  try {
    await friend.goto(link);
    await expect(heading(friend, 'Rowan invited you to ' + group)).toBeVisible();
    await expect(friend.getByText('1 member', { exact: true })).toBeVisible();
    await expect(friend).toHaveURL('/join');
    await fits(friend);
    // Many people tap a link twice.
    const twice = await friend.context().newPage();
    await twice.goto(link);
    await expect(heading(twice, 'Rowan invited you to ' + group)).toBeVisible();
    await friend.bringToFront();
    const join = friend.getByRole('button', { name: 'Join group', exact: true });
    await expect(join).toBeDisabled();
    await friend.getByLabel('Your name').fill('Nora');
    await expect(join).toBeInViewport();
    await join.tap();
    // The group is there, and they can write at once.
    const chat = messages(friend);
    await expect(chat).toBeVisible();
    await expect(friend).toHaveURL('/groups');
    await say(chat, 'Thanks for the link');
    await expect(messageWith(messages(page), 'Thanks for the link')).toBeVisible();
    const members = page.getByRole('complementary', { name: 'Members' });
    await expect(members.getByRole('group', { name: 'Online, 2' }).getByRole('button', { name: 'Nora' })).toBeVisible();

    // The invitation left no trace, not even behind the Back button.
    const code = codeOf(link);
    expect(await kept(friend)).not.toContain(code);
    expect(phone.asked.filter(request => request.includes(code))).toEqual([]);
    await friend.goBack();
    await expect(sidebar(friend, group)).toBeVisible();

    // The other tab knows nothing about it yet. It takes neither the place in
    // the group away nor the profile, which nobody could bring back.
    await twice.bringToFront();
    await twice.getByLabel('Your name').fill('Nora');
    await twice.getByRole('button', { name: 'Join group', exact: true }).tap();
    await expect(heading(twice, 'You’re already in ' + group)).toBeVisible();
    await twice.getByRole('button', { name: 'Open group', exact: true }).tap();
    await expect(messageWith(messages(twice), 'Thanks for the link')).toBeVisible();
    await twice.close();
    await friend.reload();
    await showGroup(friend, group);

    // The link is still in their messages, and it leads to the same group.
    await friend.goto(link);
    await expect(heading(friend, 'You’re already in ' + group)).toBeVisible();
    await friend.getByRole('button', { name: 'Open group', exact: true }).tap();
    await expect(messageWith(chat, 'Thanks for the link')).toBeVisible();

    // It was for one person.
    await late.page.goto(link);
    await expect(heading(late.page, 'This invitation no longer works')).toBeVisible();
    await expect(late.page.getByRole('button', { name: 'Join group' })).toHaveCount(0);
  } finally {
    await Promise.all([phone.close(), late.close()]);
  }
});

test('a phone links itself with the code of another device', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const group = randomUUID();
  await createGroup(page, group);
  await say(messages(page), 'Written at the computer');
  await expect(messageWith(messages(page), 'Written at the computer')).toBeVisible();
  const { sheet } = await showDeviceCode(page);
  // Another window makes a newer code. The sheet notices, and nothing in it moves.
  const copy = sheet.getByRole('button', { name: 'Copy link', exact: true });
  await copy.hover(); // This waits until the sheet has come to rest.
  const { x, y } = (await copy.boundingBox())!;
  const tab = await page.context().newPage();
  await showDeviceCode(tab);
  await tab.close();
  const again = sheet.getByRole('button', { name: 'New code', exact: true });
  await expect(again).toBeVisible();
  const now = (await copy.boundingBox())!;
  expect(Math.hypot(now.x - x, now.y - y)).toBeLessThan(1);
  await again.click();
  const picture = sheet.getByRole('img', { name: 'QR code for linking a device' });
  const { width, height } = (await picture.boundingBox())!;
  expect(Math.min(width, height)).toBeGreaterThanOrEqual(200);
  const code = await sheet.locator('code').innerText();
  // A code that has to be typed needs both of its ends, also on a narrow phone with large text.
  const window = page.viewportSize()!;
  await page.setViewportSize({ width: 320, height: 640 });
  await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
  expect(await sheet.evaluate(dialog => {
    const text = document.createRange();
    text.selectNodeContents(dialog.querySelector('code')!);
    const inner = text.getBoundingClientRect();
    const outer = dialog.getBoundingClientRect();
    return inner.left >= outer.left && inner.right <= outer.right;
  })).toBe(true);
  await page.evaluate(() => { document.documentElement.style.fontSize = ''; });
  await page.setViewportSize(window);

  const phone = await newPhone(browser, baseURL);
  const late = await newPhone(browser, baseURL);
  const mine = phone.page;
  try {
    // What the camera reads out of the picture.
    const link = '/link#' + code.replace('-', '');
    await mine.goto(link);
    await expect(heading(mine, 'Use your groups on this browser?')).toBeVisible();
    await expect(mine).toHaveURL('/link');
    await fits(mine);
    // It is the same person, so nothing asks for a name.
    await expect(mine.getByRole('textbox')).toHaveCount(0);
    await mine.getByRole('button', { name: 'Link this browser', exact: true }).tap();
    // The groups are what they came for, and a phone has no list of them on Home.
    await expect(mine).toHaveURL('/groups');
    await showGroup(mine, group);

    // The computer notices without a hand on it. A real phone would also tell
    // its model here.
    await expect(sheet.getByText('Android, Chrome is linked.', { exact: true })).toBeVisible();
    await sheet.getByRole('button', { name: 'Done', exact: true }).click();
    const remove = page.getByRole('button', { name: 'Remove Android, Chrome', exact: true });
    await expect(remove).toBeVisible();

    await channelRow(mine, group, 'general').tap();
    const chat = messages(mine);
    await expect(messageWith(chat, 'Written at the computer')).toBeVisible();
    await say(chat, 'Written on the phone');
    await expect(messageWith(chat, 'Written on the phone')).toBeVisible();
    expect(await kept(mine)).not.toContain(codeOf(link));
    expect(phone.asked.filter(request => request.includes(codeOf(link)))).toEqual([]);
    await mine.goto('/settings/profile');
    await expect(mine.getByLabel('Display name')).toHaveValue('Rowan');

    // Whoever took a picture of the screen comes too late.
    await late.page.goto(link);
    await late.page.getByRole('button', { name: 'Link this browser', exact: true }).tap();
    await expect(heading(late.page, 'This code no longer works')).toBeVisible();
    await late.page.getByRole('button', { name: 'Enter another code' }).tap();
    await expect(late.page.getByLabel('Code from the other device')).toBeFocused();

    // A lost phone is out with one press.
    await remove.click();
    await confirm(page, 'Remove device');
    await expect(remove).toHaveCount(0);
    await comeBack(mine);
    await mine.goto('/settings/devices');
    await expect(mine.getByText('The other device removed this one', { exact: true })).toBeVisible();
  } finally {
    await Promise.all([phone.close(), late.close()]);
  }
});
