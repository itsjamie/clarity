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
import { dropSignaling, liveMics, observeSignaling, observeVoice, receivedEnergy, recoveryCounts, replaceRoutes, voicePath } from './voice-helper';
import { chromium, expect, test, type Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off' });

async function openCreator(page: Page) {
  await page.goto('/onboarding');
  await page.getByRole('button', { name: 'Create my identity' }).click();
  await expect(page).toHaveURL('/');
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
  await page.getByLabel('Group name', { exact: true }).first().fill(title);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name: title });
  await group.getByLabel('New channel').fill('weekend');
  await group.getByRole('button', { name: 'Add channel' }).click();
  const shareStatus = group.getByRole('checkbox', { name: 'Show me online from this device' });
  await expect(shareStatus).not.toBeChecked();
  // The controlled checkbox changes only after the server commits consent.
  await shareStatus.click();
  await expect(shareStatus).toBeChecked();
  await expect(group.getByText('Online', { exact: true })).toBeVisible();
  const create = group.getByRole('button', { name: 'Create invitation' });
  delayRefresh = true;
  await page.getByRole('button', { name: 'Refresh', exact: true }).click();
  try {
    await expect(create).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Join group', exact: true })).toBeDisabled();
    await group.getByLabel('Expires after').selectOption('3600');
  } finally {
    release();
  }
  await expect(create).toBeEnabled();
  expect(invitations).toBe(0);
  await create.click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  expect(invitations).toBe(1);
  const friend = await browser.newPage({ baseURL });
  try {
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    await expect(friend.getByText('weekend', { exact: true })).toBeVisible();
    await friend.reload();
    await expect(friend.getByText('weekend', { exact: true })).toBeVisible();
    await expect(friend.getByText('Online', { exact: true })).toBeVisible();
    friend.once('dialog', dialog => dialog.accept());
    await friend.getByRole('button', { name: 'Block', exact: true }).click();
    await expect(friend.getByText('Blocked codes (1/64)')).toBeVisible();
    await friend.reload();
    await expect(friend.getByText('Blocked', { exact: true })).toBeVisible();
    await expect(friend.getByText('Online', { exact: true })).toHaveCount(0);
    await friend.getByRole('button', { name: 'Review blocks' }).click();
    await expect(friend.getByText('Blocked codes (1/64)')).toBeVisible();
    friend.once('dialog', dialog => dialog.accept());
    await friend.getByRole('button', { name: 'Unblock', exact: true }).click();
    await expect(friend.getByText('Blocked codes (0/64)')).toBeVisible();
    await page.getByRole('button', { name: 'Refresh' }).click();
    page.once('dialog', dialog => dialog.accept());
    await group.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(group.getByRole('button', { name: 'Unban' })).toBeVisible();
    await friend.getByRole('button', { name: 'Refresh' }).click();
    await expect(friend.getByText('Your groups (0)')).toBeVisible();
    await expect(friend.getByRole('navigation', { name: 'Group shortcuts' })).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('attachment transfer checks content, preserves drafts and retires deleted previews', async ({ page, browser, baseURL }) => {
  test.setTimeout(65_000);
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL, viewport: { width: 390, height: 844 }, hasTouch: true });
  try {
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    await friend.getByRole('region', { name }).getByRole('button', { name: 'Open general' }).tap();
    const shortcuts = page.getByRole('navigation', { name: 'Group shortcuts' });
    await shortcuts.getByRole('button', { name }).click();
    await expect(group).toBeFocused();
    const general = shortcuts.getByRole('group', { name })
      .getByRole('button', { name: '# general' });
    await general.click();
    const chat = group.getByRole('region', { name: 'Messages in general' });
    const recipient = friend.getByRole('region', { name: 'Messages in general' });
    await chat.getByRole('textbox', { name: 'Message', exact: true }).fill('Draft stays here');
    await expect(general).toHaveAttribute('aria-current', 'true');
    await general.click();
    await expect(chat.getByRole('textbox', { name: 'Message', exact: true })).toHaveValue('Draft stays here');
    await expect(chat).toBeInViewport();
    const input = chat.getByLabel('Choose attachment');
    await input.setInputFiles({ name: 'bad.png', mimeType: 'image/png', buffer: Buffer.from('not an image') });
    await chat.getByRole('button', { name: 'Send file' }).click();
    await expect(chat.getByText(/Check the file contents/u)).toBeVisible();
    await chat.getByRole('button', { name: 'Cancel upload' }).click();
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
    await input.setInputFiles({ name: 'game.png', mimeType: 'image/png', buffer: png });
    await chat.getByRole('button', { name: 'Send file' }).click();
    await expect(chat.getByText('File shared')).toBeVisible();
    await expect(chat.getByRole('textbox', { name: 'Message', exact: true })).toHaveValue('Draft stays here');
    await recipient.getByRole('button', { name: 'Preview image' }).tap({ timeout: 12_000 });
    const preview = recipient.getByRole('img', { name: 'Preview of game.png' });
    await expect(preview).toBeVisible();
    await expect(preview).toHaveAttribute('width', '384');
    expect(await preview.evaluate(node => (node as HTMLCanvasElement).getContext('2d')!.getImageData(8, 128, 1, 1).data[1])).toBeGreaterThan(100);
    expect(await preview.evaluate(node => node.getBoundingClientRect().right)).toBeLessThanOrEqual(390);
    const downloading = friend.waitForEvent('download');
    await recipient.getByRole('button', { name: 'Download' }).tap();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe('game.png');
    const stream = await download.createReadStream();
    const output: Buffer[] = [];
    for await (const chunk of stream) output.push(chunk as Buffer);
    expect(Buffer.concat(output).equals(png)).toBe(true);
    await download.delete();
    await recipient.getByRole('button', { name: 'Preview image' }).tap();
    await expect(preview).toBeVisible();
    page.once('dialog', dialog => dialog.accept());
    await chat.getByRole('button', { name: 'Delete message' }).click();
    await expect(preview).toHaveCount(0, { timeout: 12_000 });
    await expect(recipient.getByRole('button', { name: 'Download' })).toHaveCount(0);
    await input.setInputFiles({ name: 'plans.txt', mimeType: 'text/plain', buffer: Buffer.from('Game night') });
    await chat.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(chat.getByRole('textbox', { name: 'Message', exact: true })).toHaveValue('');
    await expect(chat.getByText('plans.txt')).toBeVisible();
    await chat.getByRole('button', { name: 'Send file' }).click();
    await expect(recipient.getByText('plans.txt')).toBeVisible({ timeout: 12_000 });
    await expect(recipient.getByRole('button', { name: 'Preview image' })).toHaveCount(0);
    const textDownload = friend.waitForEvent('download', { timeout: 12_000 });
    await recipient.getByRole('button', { name: 'Download' }).click();
    const notes = await textDownload;
    expect(notes.suggestedFilename()).toBe('plans.txt');
    const chunks: Buffer[] = [];
    for await (const chunk of await notes.createReadStream()) chunks.push(chunk as Buffer);
    expect(Buffer.concat(chunks).toString()).toBe('Game night');
    await notes.delete();
    page.once('dialog', dialog => dialog.accept());
    await group.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(recipient).toHaveCount(0);
    await expect(friend.getByText('plans.txt')).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('latest messages returns a scrolled reader to the tail without losing the draft', async ({ page }) => {
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Open general' }).click();
  const chat = group.getByRole('region', { name: 'Messages in general' });
  const draft = chat.getByRole('textbox', { name: 'Message', exact: true });
  const list = chat.getByRole('list', { name: 'Channel history' });
  for (let i = 1; i <= 7; i++) {
    const body = 'Round ' + i;
    await draft.fill(body);
    await chat.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(list.getByText(body, { exact: true })).toBeVisible();
  }
  await draft.fill('Unsent strategy');
  const distance = () => list.evaluate(node => node.scrollHeight - node.clientHeight - node.scrollTop);
  const scrollUp = async () => {
    await list.evaluate(node => { node.scrollTop = 0; });
    expect(await distance()).toBeGreaterThan(50);
  };
  const latest = chat.getByRole('button', { name: 'Latest messages' });
  await scrollUp();
  await latest.click();
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await chat.getByRole('searchbox').fill('Round');
  await chat.getByRole('button', { name: 'Search', exact: true }).click();
  await expect(chat.getByText(/Results for/)).toBeVisible();
  await scrollUp();
  await latest.click();
  await expect(chat.getByText(/Results for/)).toHaveCount(0);
  await expect.poll(distance).toBeLessThanOrEqual(1);
  await expect(draft).toHaveValue('Unsent strategy');
});

test('a throttled history poll preserves the draft and retry never posts it', async ({ page }) => {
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
  });
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  await page.getByRole('region', { name }).getByRole('button', { name: 'Open general' }).click();
  const chat = page.getByRole('region', { name: 'Messages in general' });
  const draft = chat.getByRole('textbox', { name: 'Message', exact: true });
  const send = chat.getByRole('button', { name: 'Send', exact: true });
  await draft.fill('Confirmed post');
  await send.click();
  // Waiting for the server never takes the keyboard away from the composer.
  await expect(send).toBeDisabled();
  await page.waitForTimeout(100);
  await page.keyboard.type(' and more');
  await expect(chat.getByText('Confirmed post', { exact: true })).toBeVisible();
  await expect(draft).toBeFocused();
  await expect(draft).toHaveValue('Confirmed post and more');
  await draft.fill('Next draft');
  // A throttled poll keeps the page. The next one tries again.
  throttle = true;
  await expect.poll(() => throttle, { timeout: 12_000 }).toBe(false);
  await expect(chat.getByText('Confirmed post', { exact: true })).toBeVisible();
  await expect(send).toBeEnabled();
  throttle = true;
  const retry = chat.getByRole('button', { name: 'Retry history' });
  await chat.getByRole('button', { name: 'Latest messages' }).click();
  await expect(retry).toBeVisible();
  await expect(chat.getByRole('list', { name: 'Channel history' })).toHaveCount(0);
  await expect(send).toBeDisabled();
  await expect(draft).toHaveValue('Next draft');
  await draft.fill('Unsent revision');
  await retry.click();
  await expect(chat.getByText('Confirmed post', { exact: true })).toBeVisible();
  await expect(draft).toHaveValue('Unsent revision');
  await expect(send).toBeEnabled();
  await expect(page.getByText(/Too many requests/)).toHaveCount(0);
  expect(posts).toBe(1);
});

test('a roster push refreshes the latest page without polling or losing a draft', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL });
  try {
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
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
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    await friend.getByRole('region', { name }).getByRole('button', { name: 'Open general' }).click();
    const recipient = friend.getByRole('region', { name: 'Messages in general' });
    const draft = recipient.getByRole('textbox', { name: 'Message', exact: true });
    await draft.fill('Still typing');
    await group.getByRole('button', { name: 'Open general' }).click();
    const sender = group.getByRole('region', { name: 'Messages in general' });
    await friend.setViewportSize({ width: 390, height: 480 });
    const history = recipient.getByRole('list', { name: 'Channel history' });
    for (const text of ['First push', 'Second push', 'Third push']) {
      await sender.getByRole('textbox', { name: 'Message', exact: true }).fill(text);
      const started = performance.now();
      await sender.getByRole('button', { name: 'Send', exact: true }).click();
      await expect(recipient.getByText(text, { exact: true })).toBeVisible();
      console.log('Push to visible ms', Math.round(performance.now() - started));
      await expect(draft).toHaveValue('Still typing');
    }
    await history.evaluate(node => { node.scrollTop = 0; });
    expect(await history.evaluate(node => node.scrollHeight - node.clientHeight)).toBeGreaterThan(50);
    await sender.getByRole('textbox', { name: 'Message', exact: true }).fill('While reading');
    await sender.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(history.getByText('While reading', { exact: true })).toBeVisible();
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    pushes = false;
    await expect(draft).toBeEnabled();
    await sender.getByRole('textbox', { name: 'Message', exact: true }).fill('Requested refresh');
    await sender.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(sender.getByText('Requested refresh', { exact: true })).toBeVisible();
    const message = recipient.getByText('Requested refresh', { exact: true });
    await expect(message).toHaveCount(0);
    await friend.getByRole('button', { name: 'Refresh', exact: true }).click();
    await expect(message).toBeVisible();
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    await expect(draft).toHaveValue('Still typing');
    // An edit changes no unread count. Refresh must still fetch the page.
    await sender.getByRole('button', { name: 'Edit message' }).last().click();
    await sender.getByRole('textbox', { name: 'Edit message' }).fill('Edited without a push');
    await sender.getByRole('button', { name: 'Save changes' }).click();
    await expect(sender.getByText('Edited without a push', { exact: true })).toBeVisible();
    await expect(message).toBeVisible();
    await friend.getByRole('button', { name: 'Refresh', exact: true }).click();
    await expect(history.getByText('Edited without a push', { exact: true })).toBeVisible();
    await expect(message).toHaveCount(0);
    expect(await history.evaluate(node => node.scrollTop)).toBe(0);
    await expect(draft).toHaveValue('Still typing');
  } finally {
    await friend.close();
  }
});

test('channel history survives offline delivery and live access removal closes chat', async ({ page, browser, baseURL }) => {
  test.setTimeout(60_000);
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL });
  const open = async (user: Page) => {
    const selected = user.getByRole('region', { name });
    await selected.getByRole('button', { name: 'Open general' }).click();
    const chat = selected.getByRole('region', { name: 'Messages in general' });
    await expect(chat).toBeVisible();
    return chat;
  };
  try {
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    await expect(friend.getByRole('region', { name })).toBeVisible();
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
    const sender = await open(page);
    const text = '<b>Game night?</b> ' + randomUUID();
    await sender.getByRole('textbox', { name: 'Message', exact: true }).fill(text);
    await sender.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(sender.getByText(text, { exact: true })).toHaveCount(1);
    await expect(sender.getByRole('textbox')).toHaveValue('');
    await friend.goto('/groups');
    const badge = friend.getByRole('region', { name }).getByText('1 unread', { exact: true });
    await expect(badge).toBeVisible();
    await friend.evaluate(() => {
      Object.defineProperty(document, 'hasFocus', { configurable: true, value: () => false });
    });
    const recipient = await open(friend);
    await expect(recipient.getByText(text, { exact: true })).toBeVisible();
    await expect(recipient.getByRole('separator', { name: 'New messages' })).toBeVisible();
    await expect(badge).toBeVisible();
    await recipient.getByRole('button', { name: 'Mark read' }).click();
    await expect(badge).toHaveCount(0);
    await expect(recipient.getByRole('separator', { name: 'New messages' })).toHaveCount(0);
    const picker = recipient.locator('details.groups-reactions');
    await picker.locator('summary').click();
    const like = picker.getByRole('button', { name: 'like', exact: true });
    const love = picker.getByRole('button', { name: 'love', exact: true });
    await like.click();
    await expect(like).toHaveAttribute('aria-pressed', 'true');
    await love.click();
    await expect(like).toHaveAttribute('aria-pressed', 'false');
    await expect(love).toHaveAttribute('aria-pressed', 'true');
    await love.click();
    await expect(picker.locator('summary')).toHaveText('React');
    await like.click();
    await expect(sender.locator('summary span[title="like"]')).toHaveText(/1/u, { timeout: 12_000 });
    await picker.locator('summary').click();
    const response = 'See you there ' + randomUUID();
    await recipient.getByRole('button', { name: 'Reply', exact: true }).click();
    await expect(recipient.getByRole('textbox')).toBeFocused();
    await recipient.getByRole('textbox').fill(response);
    await recipient.getByRole('button', { name: 'Cancel reply' }).click();
    await expect(recipient.getByRole('textbox')).toHaveValue(response);
    await recipient.getByRole('button', { name: 'Reply', exact: true }).click();
    await recipient.getByRole('button', { name: 'Send', exact: true }).click();
    await friend.getByRole('button', { name: 'Reconnect', exact: true }).click();
    expect(interrupted).toBe(true);
    await recipient.getByRole('button', { name: 'Retry send' }).click();
    await expect(recipient.getByRole('textbox')).toHaveValue('');
    await expect(recipient.getByText(response)).toHaveCount(1);
    await expect(recipient.getByText(response)).toBeVisible();
    await expect(sender.getByText(response)).toBeVisible({ timeout: 12_000 });
    await expect(sender.locator('blockquote')).toContainText(text);
    await expect(recipient.locator('blockquote')).toContainText(text);
    const amended = 'Updated time ' + randomUUID();
    const draft = sender.getByRole('textbox', { name: 'Message', exact: true });
    await draft.fill('still writing');
    await sender.getByRole('button', { name: 'Edit message' }).click();
    await sender.getByRole('textbox', { name: 'Edit message' }).fill(amended);
    await sender.getByRole('button', { name: 'Save changes' }).click();
    await expect(sender.getByText(amended)).toBeVisible();
    await expect(recipient.getByText(amended)).toBeVisible({ timeout: 12_000 });
    await expect(recipient.getByText(text)).toHaveCount(0);
    await expect(recipient.locator('blockquote')).toHaveText('Original message unavailable');
    await expect(recipient.locator('summary span[title="like"]')).toHaveCount(0);
    await recipient.getByRole('searchbox', { name: 'Search messages' }).fill('updated TIME');
    await recipient.getByRole('button', { name: 'Search', exact: true }).click();
    await expect(recipient.getByText(response)).toHaveCount(0);
    await expect(recipient.getByText(amended)).toBeVisible();
    await expect(recipient.getByRole('listitem').filter({ hasText: amended }).getByRole('button')).toHaveText(['Reply']);
    await expect(badge).toHaveCount(0);
    page.once('dialog', dialog => dialog.accept());
    await sender.getByRole('button', { name: 'Delete message' }).click();
    await expect(sender.getByText(amended)).toHaveCount(0);
    await expect(draft).toHaveValue('still writing');
    await expect(recipient.getByText(amended)).toHaveCount(0, { timeout: 12_000 });
    await expect(recipient.getByText('No messages on this page.')).toBeVisible();
    await recipient.getByRole('button', { name: 'Latest messages' }).click();
    await expect(recipient.getByText(response)).toBeVisible();
    page.once('dialog', dialog => dialog.accept());
    await group.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(recipient).toHaveCount(0);
    await expect(friend.getByText(response)).toHaveCount(0);
  } finally {
    await friend.close();
  }
});

test('recover a membership on a fresh profile and retire the old primary', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  const title = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(title);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name: title });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const invite = await group.locator('[role=status] input[readonly]').inputValue();
  const old = await browser.newPage({ baseURL });
  const fresh = await browser.newPage({ baseURL });
  try {
    for (const profile of [old, fresh]) {
      await profile.goto('/onboarding');
      await profile.getByRole('button', { name: 'Create my identity' }).click();
      await expect(profile).toHaveURL('/');
      await profile.goto('/groups');
    }
    await old.getByLabel('Invitation code', { exact: true }).fill(invite);
    await old.getByRole('button', { name: 'Join group' }).click();
    await expect(old.getByRole('heading', { name: title })).toBeVisible();
    await old.getByText('Account recovery', { exact: true }).click();
    old.once('dialog', dialog => dialog.accept());
    await old.getByRole('button', { name: 'Create recovery code' }).click();
    const code = await old.getByLabel('One-time recovery code').inputValue();
    await fresh.getByText('Account recovery', { exact: true }).click();
    await fresh.getByLabel('Recovery code', { exact: true }).fill(code);
    fresh.once('dialog', dialog => dialog.accept());
    await fresh.getByRole('button', { name: 'Recover groups' }).click();
    await expect(fresh.getByRole('heading', { name: title })).toBeVisible();
    await fresh.reload();
    await expect(fresh.getByRole('heading', { name: title })).toBeVisible();
    await old.getByRole('button', { name: 'Refresh', exact: true }).click();
    await expect(old.getByRole('alert')).toBeVisible();
    await expect(old.getByRole('heading', { name: title })).toHaveCount(0);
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
  for (const path of ['/', '/groups', '/friends', '/settings', '/welcome', '/onboarding', '/present/demo', '/r/demo']) {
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
  const group = (user: Page) => user.getByRole('region', { name });
  const badge = (user: Page) => group(user).getByText(/^\d+ unread$/u);
  const chat = (user: Page) => group(user).getByRole('region', { name: 'Messages in general' });
  const boundary = (user: Page) => chat(user).getByRole('separator', { name: 'New messages' });
  const open = (user: Page) => group(user).getByRole('button', { name: 'Open general' }).click();
  const root = await mkdtemp(resolve(tmpdir(), 'clarity-linked-'));
  const binary = resolve('../target/release', process.platform === 'win32' ? 'clarity-server.exe' : 'clarity-server');
  const launch = () => spawn(binary, [], {
    cwd: root, windowsHide: true, stdio: 'ignore',
    env: {
      ...process.env, APP_ENV: 'development', APP_BIND_ADDRESS: origin.host,
      PUBLIC_BASE_URL: origin.origin, ALLOWED_ORIGINS: origin.origin,
      GROUPS_DB_PATH: resolve(root, 'groups.db'), METRICS_BIND_ADDRESS: '', VOICE_ADDRESS: '',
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
    await page.getByLabel('Group name', { exact: true }).first().fill(name);
    await page.getByRole('button', { name: 'Create group' }).click();
    await group(page).getByRole('button', { name: 'Create invitation' }).click();
    const invite = await group(page).locator('[role=status] input[readonly]').inputValue();
    for (const user of readers) {
      await user.goto('/onboarding');
      await user.getByRole('button', { name: 'Create my identity' }).click();
      await expect(user).toHaveURL('/');
      await user.goto('/groups');
    }
    await primary.getByLabel('Invitation code', { exact: true }).fill(invite);
    await primary.getByRole('button', { name: 'Join group' }).click();
    await expect(group(primary)).toBeVisible();
    for (const user of readers) await user.getByText('Linked devices', { exact: true }).click();
    const key = await primary.getByLabel('This device public key').inputValue();
    await primary.getByLabel('New device public key').fill(await linked.getByLabel('This device public key').inputValue());
    primary.once('dialog', dialog => dialog.accept());
    await primary.getByRole('button', { name: 'Authorize device' }).click();
    await expect(primary.getByRole('button', { name: 'Revoke device' })).toBeVisible();
    await linked.getByLabel('Primary public key').fill(key);
    await linked.getByRole('button', { name: 'Use linked identity' }).click();
    await expect(group(linked)).toBeVisible();
    for (const user of readers) {
      await user.goto('about:blank');
      await user.addInitScript(() => {
        Object.defineProperty(document, 'hasFocus', { value: () => false });
        Object.defineProperty(window, 'setInterval', { value: () => 0 });
      });
    }
    await open(page);
    const posts = ['Game tonight?', 'Starting at eight'];
    async function verifyHistory(user: Page) {
      for (const text of posts) await expect(chat(user).getByText(text, { exact: true })).toBeVisible();
      await expect(chat(user)).toContainText(/Game tonight\?[\s\S]*Starting at eight/u);
    }
    for (const text of posts) {
      await chat(page).getByRole('textbox', { name: 'Message', exact: true }).fill(text);
      await chat(page).getByRole('button', { name: 'Send', exact: true }).click();
      await expect(chat(page).getByText(text, { exact: true })).toBeVisible();
    }
    await restart();
    for (const user of readers) {
      await expect(badge(user)).toHaveText('2 unread');
      await open(user);
      await verifyHistory(user);
      await expect(boundary(user)).toBeVisible();
    }
    const draft = chat(primary).getByRole('textbox', { name: 'Message', exact: true });
    await draft.fill('Still typing');
    await chat(linked).getByRole('button', { name: 'Mark read' }).click();
    for (const user of readers) {
      await expect(badge(user)).toHaveCount(0);
      await expect(boundary(user)).toHaveCount(0);
    }
    await expect(draft).toHaveValue('Still typing');
    await restart();
    for (const user of readers) {
      await open(user);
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
  await page.getByLabel('Group name', { exact: true }).first().fill(title);
  await page.getByRole('button', { name: 'Create group' }).click();
  await expect(page.getByRole('heading', { name: title })).toBeVisible();
  const other = await browser.newPage({ baseURL });
  try {
    await other.goto('/onboarding');
    await other.getByRole('button', { name: 'Create my identity' }).click();
    await expect(other).toHaveURL('/');
    await other.goto('/groups');
    for (const profile of [page, other]) {
      await profile.getByText('Linked devices', { exact: true }).click();
    }
    const primary = await page.getByLabel('This device public key').inputValue();
    const secondary = await other.getByLabel('This device public key').inputValue();
    await page.getByLabel('New device public key').fill(secondary);
    page.once('dialog', dialog => dialog.accept());
    await page.getByRole('button', { name: 'Authorize device' }).click();
    const revoke = page.getByRole('button', { name: 'Revoke device' });
    await expect(revoke).toBeVisible();
    await other.getByLabel('Primary public key').fill(primary);
    await other.getByRole('button', { name: 'Use linked identity' }).click();
    const group = other.getByRole('heading', { name: title });
    await expect(group).toBeVisible();
    await other.reload();
    await expect(group).toBeVisible();
    page.once('dialog', dialog => dialog.accept());
    await revoke.click();
    await expect(revoke).toHaveCount(0);
    await other.getByRole('button', { name: 'Refresh', exact: true }).click();
    await expect(group).toHaveCount(0);
    await other.reload();
    await expect(other.getByRole('alert')).toBeVisible();
    await expect(group).toHaveCount(0);
  } finally {
    await other.close();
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
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL });
  try {
    await observeVoice(friend);
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    const otherGroup = friend.getByRole('region', { name });
    await otherGroup.getByRole('checkbox', { name: 'Show me online from this device' }).click();
    const shareChannel = otherGroup.getByRole('checkbox', { name: 'Also show my voice channel to group members' });
    await expect(shareChannel).not.toBeChecked();
    await otherGroup.getByRole('button', { name: /Join voice.*Lounge/ }).click();
    await expect(friend.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
    const refresh = page.getByRole('button', { name: 'Refresh', exact: true });
    const listed = group.getByText(/^In voice:/u);
    const sidebar = page.getByRole('navigation', { name: 'Group shortcuts' }).getByRole('group', { name });
    const lounge = sidebar.getByRole('button', { name: 'Voice · Lounge' });
    await lounge.click();
    await expect(group.getByRole('button', { name: /Join voice.*Lounge/ })).toBeVisible();
    await expect(sidebar.getByText('Muted')).toHaveCount(0);
    await refresh.click();
    await expect(group.getByRole('button', { name: 'Ban', exact: true })).toBeVisible();
    await expect(listed).toHaveCount(0);
    await shareChannel.click();
    await expect(shareChannel).toBeChecked();
    await expect(listed).toHaveCount(1);
    await friend.getByRole('button', { name: 'Leave voice' }).click();
    await expect(listed).toHaveCount(0);
    await otherGroup.getByRole('button', { name: /Join voice.*Lounge/ }).click();
    await expect(listed).toHaveCount(1);
    await shareChannel.click();
    await expect(shareChannel).not.toBeChecked();
    await expect(listed).toHaveCount(0);
    await group.getByRole('button', { name: /Join voice.*Lounge/ }).click();
    for (const user of [page, friend]) {
      await expect(user.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
      expect(await liveMics(user)).toBe(0);
    }
    // The friend opted out of group-wide listing but is visible to callers.
    const mutedRows = group.locator('span').filter({ hasText: /^Muted$/u });
    await expect(mutedRows).toHaveCount(2);
    await expect(lounge).toHaveAttribute('aria-current', 'true');
    await expect(sidebar.getByText('Muted', { exact: true })).toHaveCount(2);
    await friend.getByText('Audio devices', { exact: true }).click();
    await friend.getByRole('button', { name: 'Test microphone' }).click();
    await expect(friend.getByRole('meter', { name: 'Microphone level' })).toBeVisible();
    expect(await receivedEnergy(page)).toBe(0);
    await friend.getByRole('button', { name: 'Stop test' }).click();
    await expect.poll(() => liveMics(friend)).toBe(0);
    await friend.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
    await expect.poll(() => liveMics(friend)).toBe(1);
    await expect(mutedRows).toHaveCount(1);
    await expect(group.getByText('Speaking', { exact: true })).toBeVisible({ timeout: 10_000 });
    await expect(sidebar.getByText('Speaking', { exact: true })).toBeVisible({ timeout: 10_000 });
    await friend.getByRole('button', { name: 'Deafen', exact: true }).click();
    await expect(mutedRows).toHaveCount(2);
    await expect.poll(() => liveMics(friend)).toBe(0);
    await friend.getByRole('button', { name: 'Undeafen' }).click();
    await friend.getByRole('checkbox', { name: 'Push to talk' }).check();
    await friend.keyboard.down('v');
    await expect.poll(() => liveMics(friend)).toBe(1);
    await friend.evaluate(() => window.dispatchEvent(new Event('blur')));
    await expect.poll(() => liveMics(friend)).toBe(0);
    await friend.keyboard.up('v');
    await friend.getByRole('checkbox', { name: 'Push to talk' }).uncheck();
    await friend.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    await expect.poll(() => liveMics(friend)).toBe(1);
    await page.getByRole('button', { name: 'Refresh', exact: true }).click();
    page.once('dialog', dialog => dialog.accept());
    await group.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(group.getByRole('button', { name: 'Unban' })).toBeVisible();
    await expect.poll(() => liveMics(friend)).toBe(0);
    await expect(friend.getByText('Voice connected', { exact: true })).toHaveCount(0);
    await expect(friend.getByText(/Your access changed/)).toBeVisible();
    await expect(friend.getByRole('button', { name: 'Reconnect', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Leave voice' }).click();
    await expect(page.getByRole('region', { name: 'Voice session' })).toHaveCount(0);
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
  let rejectRemoval = true;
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
  const group = page.getByRole('region', { name });
  const connected = (user: Page) => user.getByText('Voice connected', { exact: true });
  const unmute = (user: Page) => user.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
  async function join(user: Page) {
    if (user !== page) {
      await observeVoice(user);
      await group.getByRole('button', { name: 'Create invitation' }).click();
      const invite = await group.locator('[role=status] input[readonly]').inputValue();
      await user.goto('/onboarding');
      await user.getByRole('button', { name: 'Create my identity' }).click();
      await expect(user).toHaveURL('/');
      await user.goto('/groups');
      await user.getByLabel('Invitation code', { exact: true }).fill(invite);
      await user.getByRole('button', { name: 'Join group' }).click();
    }
    await user.getByRole('region', { name }).getByRole('button', { name: /Join voice.*Lounge/ }).click();
    await expect(connected(user)).toBeVisible({ timeout: 12_000 });
  }
  try {
    await once(proxy.listen(17881, '127.0.0.1'), 'listening');
    await observeVoice(page);
    await observeSignaling(page);
    await openCreator(page);
    await page.getByLabel('Group name', { exact: true }).first().fill(name);
    await page.getByRole('button', { name: 'Create group' }).click();
    await join(page);
    await join(banned);
    await unmute(page);
    await unmute(banned);
    for (const user of [page, banned]) {
      await expect.poll(() => receivedEnergy(user), { timeout: 10_000 }).toBeGreaterThan(0);
    }
    await page.getByRole('button', { name: 'Refresh', exact: true }).click();
    page.once('dialog', dialog => dialog.accept());
    const before = await recoveryCounts(page);
    expect(attempts).toBe(0);
    expect(await voiceMetrics()).toEqual({ failures: 0, idle: false });
    const start = performance.now();
    await group.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(banned.getByText(/Your access changed/)).toBeVisible();
    await expect.poll(() => liveMics(banned)).toBe(0);
    const revoked = performance.now();
    await expect.poll(() => liveMics(page), { intervals: [25, 50, 100], timeout: 8000 }).toBe(0);
    const stopped = performance.now();
    expect(attempts).toBeGreaterThanOrEqual(3);
    await expect(connected(page)).toBeVisible({ timeout: 20_000 });
    const after = await recoveryCounts(page);
    await expect.poll(voiceMetrics).toEqual({ failures: 2, idle: false });
    expect(attempts).toBe(6);
    expect(after.sockets).toBe(before.sockets);
    expect(after.peers).toBeGreaterThan(before.peers);
    expect(after.captures).toBe(before.captures);
    await join(next);
    await unmute(page);
    await expect.poll(() => receivedEnergy(next), { timeout: 10_000 }).toBeGreaterThan(0);
    await expect(connected(banned)).toHaveCount(0);
    expect(await receivedEnergy(banned)).toBe(0);
    console.log('Failed eviction ms', { revoked: Math.round(revoked - start), stopped: Math.round(stopped - start) });
    rejectRemoval = false;
    for (const user of [page, next]) {
      await user.getByRole('button', { name: 'Leave voice' }).click();
      await expect(connected(user)).toHaveCount(0);
    }
    await expect.poll(voiceMetrics, { timeout: 8000 }).toEqual({ failures: 2, idle: true });
  } finally {
    proxy.close();
    proxy.closeAllConnections();
    await Promise.all([banned.close(), next.close()]);
  }
});

function startVoicePeer(tag: string, chat: boolean) {
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const executable = tag ? 'voice_picker_peer' : 'voice_peer';
  const profile = process.env.CLARITY_VOICE_RELEASE === '1' ? 'release' : 'debug';
  const peer = spawn(resolve('../target', profile, 'examples', executable + suffix), [], {
    windowsHide: true, env: { ...process.env, CLARITY_TEST_CHANNEL: chat ? '1' : undefined, CLARITY_PICKER_TAG: tag },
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
  const start = () => spawn(binary, ['--bind', '127.0.0.1'], {
    windowsHide: true, stdio: 'ignore', env: { ...process.env, LIVEKIT_CONFIG: config },
  });
  const other = process.env.CLARITY_VOICE_NATIVE === '1' ? undefined : await browser.newPage({ baseURL });
  const users = other ? [page, other] : [page];
  let native: ReturnType<typeof startVoicePeer> | undefined;
  let relay = start();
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
  const connected = (user: Page) => user.getByText('Voice connected', { exact: true });
  async function talk() {
    const mark = native?.read().length;
    for (const user of users) {
      await user.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    }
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
    await page.getByLabel('Group name', { exact: true }).first().fill(name);
    await page.getByRole('button', { name: 'Create group' }).click();
    const group = page.getByRole('region', { name });
    await group.getByRole('button', { name: 'Create invitation' }).click();
    const invite = await group.locator('[role=status] input[readonly]').inputValue();
    if (other) {
      await other.goto('/onboarding');
      await other.getByRole('button', { name: 'Create my identity' }).click();
      await expect(other).toHaveURL('/');
      await other.goto('/groups');
      await other.getByLabel('Invitation code', { exact: true }).fill(invite);
      await other.getByRole('button', { name: 'Join group' }).click();
    } else {
      native = startVoicePeer('', false);
      native.peer.stdin.write(invite + '\n');
      await native.wait('Connected');
    }
    for (const user of users) {
      await user.getByRole('region', { name }).getByRole('button', { name: /Join voice.*Lounge/ }).click();
      await expect(connected(user)).toBeVisible({ timeout: 12_000 });
    }
    await talk();
    const snapshots = await Promise.all(users.map(async user => ({ user, before: await recoveryCounts(user) })));
    const loss = native?.read().length;
    const cut = performance.now();
    await stop();
    await Promise.all(users.map(async user => {
      await expect.poll(() => liveMics(user), { timeout: 15_000 }).toBe(0);
      await expect(connected(user)).toHaveCount(0);
    }));
    await native?.wait('Recovering', loss);
    const muted = performance.now();
    // Keep the process down through the first 1.5 second recovery attempt.
    await new Promise(resolve => setTimeout(resolve, 3000));
    const restart = native?.read().length;
    relay = start();
    await ready();
    await Promise.all(snapshots.map(async ({ user, before }) => {
      await expect(connected(user)).toBeVisible({ timeout: 40_000 });
      const after = await recoveryCounts(user);
      expect(after.sockets).toBe(before.sockets);
      expect(after.peers).toBeGreaterThan(before.peers);
      expect(after.captures).toBe(before.captures);
      expect(await liveMics(user)).toBe(0);
      await expect(user.getByRole('button', { name: 'Unmute microphone', exact: true })).toBeVisible();
    }));
    if (native) {
      await native.wait('Connected', restart);
      expect(native.read().slice(loss)).not.toContain('Publishing');
      expect(await receivedEnergy(page)).toBe(0);
    }
    const restored = performance.now();
    expect(restored - cut).toBeLessThan(60_000);
    await talk();
    console.log('Relay restart ms', { muted: Math.round(muted - cut), rejoined: Math.round(restored - cut),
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
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const invite = await group.locator('[role=status] input[readonly]').inputValue();
  const listener = await browser.newPage({ baseURL });
  const retry = page.getByText('Reconnecting voice…', { exact: true });
  const connected = page.getByText('Voice connected', { exact: true });
  const unmute = page.getByRole('button', { name: 'Unmute microphone', exact: true });
  const ptt = page.getByRole('checkbox', { name: 'Push to talk' });
  async function recover(mediaOnly = false) {
    const before = await dropSignaling(page, mediaOnly);
    await expect(retry).toBeVisible();
    await expect.poll(() => liveMics(page)).toBe(0);
    await expect(connected).toBeVisible({ timeout: 20_000 });
    const after = await recoveryCounts(page);
    if (mediaOnly) expect(after.sockets).toBe(before.sockets);
    else expect(after.sockets).toBeGreaterThan(before.sockets);
    expect(after.peers).toBeGreaterThan(before.peers);
    // Even a short-lived automatic microphone request would leave a new track.
    expect(after.captures).toBe(before.captures);
    expect(await liveMics(page)).toBe(0);
    await expect(listener.getByText('Voice connected', { exact: true })).toBeVisible();
  }
  try {
    await observeVoice(listener);
    await listener.goto('/onboarding');
    await listener.getByRole('button', { name: 'Create my identity' }).click();
    await expect(listener).toHaveURL('/');
    await listener.goto('/groups');
    await listener.getByLabel('Invitation code', { exact: true }).fill(invite);
    await listener.getByRole('button', { name: 'Join group' }).click();
    for (const user of [listener, page]) {
      await user.getByRole('region', { name }).getByRole('button', { name: /Join voice.*Lounge/ }).click();
      await expect(user.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
    }
    await unmute.click();
    await expect.poll(() => receivedEnergy(listener)).toBeGreaterThan(0);
    await recover();
    const baseline = await receivedEnergy(listener);
    await unmute.click();
    await expect.poll(() => receivedEnergy(listener), { timeout: 10_000 }).toBeGreaterThan(baseline);
    await recover(true);
    await ptt.check();
    await page.getByRole('button', { name: 'Deafen', exact: true }).click();
    await recover();
    await expect(ptt).toBeChecked();
    await expect(ptt).toBeDisabled();
    await page.getByRole('button', { name: 'Undeafen' }).click();
    await expect(ptt).toBeEnabled();
    const cancelled = await dropSignaling(page);
    await expect(retry).toBeVisible();
    await page.getByRole('button', { name: 'Leave voice' }).click();
    const reconnect = page.getByRole('button', { name: 'Reconnect', exact: true });
    await expect(reconnect).toBeVisible();
    // Observe past the 1.5-second first redial to catch uncancelled timers.
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 2300)));
    expect(await recoveryCounts(page)).toEqual(cancelled);
    await expect(reconnect).toBeVisible();
  } finally {
    await listener.close();
  }
});

test('private voice forced relay rotates credentials in place and reauthorizes after redial', async ({ page, browser, baseURL }) => {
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
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const invite = await group.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL });
  const users = [page, friend];
  const connected = (user: Page) => user.getByText('Voice connected', { exact: true });
  const unmute = (user: Page) => user.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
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
    return [before[0].ids, before[1].ids] as const;
  };
  try {
    await observeVoice(friend, transport);
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(invite);
    await friend.getByRole('button', { name: 'Join group' }).click();
    for (const user of users) {
      await user.getByRole('region', { name }).getByRole('button', { name: /Join voice.*Lounge/ }).click();
      await expect(connected(user)).toBeVisible({ timeout: 15_000 });
      await unmute(user);
    }
    const initial = await checkAudio();
    for (const user of users) await expect(user.getByText('Voice server via TURN')).toBeVisible({ timeout: 10_000 });
    await expect.poll(async () => (await sample()).every(s => s.verified && s.renewed),
      { timeout: 35_000, message: 'All peer configurations must rotate past original TURN expiry' }).toBe(true);
    expect(await checkAudio()).toEqual(initial);
    const before = await dropSignaling(page);
    await expect(page.getByText('Reconnecting voice…', { exact: true })).toBeVisible();
    await expect(connected(page)).toBeVisible({ timeout: 20_000 });
    expect((await recoveryCounts(page)).sockets).toBeGreaterThan(before.sockets);
    expect(await liveMics(page)).toBe(0);
    await unmute(page);
    const [redial, listener] = await checkAudio();
    expect(redial.every(index => index >= before.peers)).toBe(true);
    expect(listener).toEqual(initial[1]);
  } finally {
    await friend.close();
  }
});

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
        const analyser = context.createAnalyser();
        analyser.smoothingTimeConstant = 0;
        context.createMediaStreamSource(element.srcObject).connect(analyser);
        return [analyser];
      });
      await new Promise(resolve => setTimeout(resolve, 180));
      return analysers.map(analyser => {
        const bins = new Float32Array(analyser.frequencyBinCount);
        analyser.getFloatFrequencyData(bins);
        const index = Math.round(frequency * analyser.fftSize / context.sampleRate);
        return { excluded: bins[Math.round(1520 * analyser.fftSize / context.sampleRate)]!, peak: bins[index]!, side: Math.max(bins[index - 5]!, bins[index + 5]!) };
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

async function watchNewShare(viewer: Page) {
  const button = viewer.getByRole('button', { name: /^Watch / });
  await expect(button).toHaveCount(1);
  const label = await button.getAttribute('aria-label') ?? await button.innerText();
  await button.click();
  return label.slice('Watch '.length);
}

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
    await page.getByLabel('Group name', { exact: true }).first().fill(name);
    await page.getByRole('button', { name: 'Create group' }).click();
    const group = page.getByRole('region', { name });
    for (let i = 0; i < 10; i++) {
      const user = i ? await browser.newPage({ baseURL }) : page;
      if (i) {
        peers.push(user);
        if (i === 2 && link && replacement) {
          await observeSignaling(user);
          await observeVoice(user, undefined, link.ports);
        } else await observeVoice(user);
        await group.getByRole('button', { name: 'Create invitation' }).click();
        const code = page.locator('[role=status] input[readonly]');
        await expect(code, 'Invitation issued for participant ' + (i + 1)).toBeVisible({ timeout: 12_000 });
        const token = await code.inputValue({ timeout: 2000 });
        await user.goto('/onboarding');
        await user.getByRole('button', { name: 'Create my identity' }).click();
        await expect(user).toHaveURL('/');
        await user.goto('/groups');
        const invitation = user.getByLabel('Invitation code', { exact: true });
        await expect(invitation, 'Groups ready for participant ' + (i + 1)).toBeVisible({ timeout: 12_000 });
        await invitation.fill(token);
        await user.getByRole('button', { name: 'Join group' }).click();
        await expect(user.getByRole('region', { name })).toBeVisible({ timeout: 12_000 });
      }
      await user.getByRole('region', { name }).getByRole('button', { name: /Join voice.*Lounge/ }).click();
      await expect(user.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
      await user.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
      await expect(user.getByText('Microphone on', { exact: true })).toBeVisible();
    }
    await Promise.all(peers.map(async user => {
      await expect(user.getByRole('slider', { name: /Volume for/ })).toHaveCount(9);
      await expect.poll(() => receivedEnergy(user), { timeout: 10_000 }).toBeGreaterThan(0);
    }));
    console.log('Ten profiles joined voice after nine invitation redemptions and received audio');
    const second = peers[1]!;
    const viewer = peers[2]!;
    const listener = peers[3]!;
    if (link) await identifyMics(viewer);
    const { sinks, tone } = await observeSinks(viewer);
    await installDisplay(page, 'red');
    await installDisplay(second, 'lime');
    await page.getByRole('checkbox', { name: 'Include computer audio' }).check();
    await page.getByRole('button', { name: 'Share screen', exact: true }).click();
    const firstAccount = await watchNewShare(viewer);
    await decodedScreen(viewer, firstAccount, 0);
    await expect.poll(() => liveDisplayTracks(page)).toBe(2);
    const volume = viewer.getByRole('slider', { name: 'Screen volume for ' + firstAccount });
    const voiceVolume = viewer.getByRole('slider', { name: 'Volume for ' + firstAccount, exact: true });
    const original = await voiceVolume.inputValue();
    // The display oscillator is 440 Hz. Require decoded PCM at that
    // frequency on a playing sink, independent of the speech tracks.
    await expect.poll(() => tone(440), { timeout: 10_000, message: 'Expected a decoded 440 Hz display tone' }).toBe(true);
    if (!duration && !link && !process.env.CLARITY_VOICE_REMOTE_IP) {
      await viewer.getByText('Audio devices', { exact: true }).click();
      const speakers = viewer.getByRole('combobox', { name: 'Speakers', exact: true });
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
      await expect(speakers.locator('option:checked')).toHaveText('Selected speakers unavailable');
      const warning = viewer.getByText(/Reconnect your speakers/);
      await expect(warning).toContainText('Your microphone is still on.');
      expect(await liveMics(viewer)).toBe(1);
      await expect.poll(() => sinks.evaluate(elements => elements.every(el => el.muted && !el.srcObject))).toBe(true);
      await viewer.evaluate(() => { window.dispatchEvent(new Event('restore-output')); });
      await expect.poll(routed).toBe(10);
      await expect(warning).toHaveCount(0);
      await expect.poll(() => tone(440)).toBe(true);
      await speakers.selectOption({ value: '' });
      await viewer.getByText('Audio devices', { exact: true }).click();
    }
    await volume.press('Home');
    await expect(volume).toHaveValue('0');
    await expect(voiceVolume).toHaveValue(original);
    await expect.poll(() => sinks.evaluate(elements =>
      elements.some(element => element.srcObject && element.volume === 0 && element.muted))).toBe(true);
    await second.getByLabel('Next capture').selectOption('motion');
    await second.getByRole('button', { name: 'Share screen', exact: true }).click();
    const secondAccount = await watchNewShare(viewer);
    await decodedScreen(viewer, secondAccount, 1);
    await decodedScreen(viewer, firstAccount, 0);
    const quality = viewer.getByLabel('Screen quality for ' + firstAccount);
    const text = viewer.getByLabel('Screen from ' + firstAccount, { exact: true });
    const motion = viewer.getByLabel('Screen from ' + secondAccount, { exact: true });
    const resolution = (name: string) => viewer.getByLabel('Screen from ' + name, { exact: true })
      .evaluate((video: HTMLVideoElement) => [video.videoWidth, video.videoHeight]);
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
      const stats = viewer.getByLabel('Screen statistics for ' + firstAccount);
      for (let cycle = 0; cycle < 4; cycle++) {
        for (const mode of ['saving', 'auto'] as const) {
          await checkTextSwitch(page, text, stats, quality, cycle + 1, mode);
        }
        await expect.poll(() => advancingMics(listener)).toBe(9);
      }
    }
    if (link && replacement) {
      await verifyMediaPath(link, motion);
      const mutedBytes = await mutedShareBytes(link, motion);
      console.log('Bytes received in one second of muted display audio', mutedBytes);
      expect(mutedBytes).toBe(0);
      await volume.press('End');
      await expect.poll(() => tone(440), { timeout: 10_000 }).toBe(true);
      await expect(voiceVolume).toHaveValue(original);
      await viewer.getByRole('button', { name: 'Mute ' + firstAccount + ' for me', exact: true }).click();
      await verifyLocalMute(link, motion);
      await expect.poll(() => advancingMics(listener)).toBe(9);
      await viewer.getByRole('button', { name: 'Unmute ' + firstAccount + ' for me', exact: true }).click();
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
      await expect(viewer.getByText('Voice interrupted', { exact: true })).toBeVisible({ timeout: 30_000 });
      await expect(viewer.getByText('Voice connected', { exact: true })).toHaveCount(0);
      console.log('Viewer reported UDP interruption (ms)', Math.round(performance.now() - cut));
      await expect.poll(() => liveMics(viewer), { timeout: 45_000 }).toBe(0);
      console.log('Viewer stopped capture after UDP loss (ms)', Math.round(performance.now() - cut));
      await expect(viewer.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 30_000 });
      await expect(viewer.getByRole('button', { name: 'Unmute microphone', exact: true })).toBeVisible();
      await expect(viewer.getByRole('button', { name: /^Watch / })).toHaveCount(2);
      await identifyMics(viewer);
      expect(await recoveryCounts(viewer)).toEqual({ ...before, peers: before.peers * 2 });
      expect(await liveMics(viewer)).toBe(0);
      console.log('Nine microphone streams recovered muted (ms)', Math.round(performance.now() - cut));
      for (const account of [firstAccount, secondAccount]) {
        await viewer.getByRole('button', { name: 'Watch ' + account, exact: true }).click();
      }
      await decodedScreen(viewer, firstAccount, 0);
      await decodedScreen(viewer, secondAccount, 1);
      await verifyMediaPath(replacement, motion);
      await expect.poll(() => advancingMics(listener)).toBe(8);
      await viewer.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
      await expect.poll(() => liveMics(viewer)).toBe(1);
      await expect.poll(() => advancingMics(listener), { timeout: 10_000 }).toBe(9);
      await verifyMediaPath(replacement, motion);
      console.log('Both screens and explicit microphone reopen verified on replacement path');
    }
    if (!duration) {
      const textStats = viewer.getByLabel('Screen statistics for ' + firstAccount);
      await quality.selectOption('saving');
      if (qualityLab) {
        await expect(textStats).toHaveText(/1920x1080 .* [1-6] fps .* kbps/, { timeout: 15_000 });
        expect(await glyphFidelity(text)).toBeGreaterThan(0.80);
      } else {
        await expect.poll(() => resolution(firstAccount), { timeout: 15_000 }).toEqual([320, 180]);
        await expect(textStats).toHaveText(/320x180.*fps.*kbps/, { timeout: 12_000 });
      }
      await expect.poll(() => resolution(secondAccount)).toEqual(qualityLab ? [1920, 1080] : [640, 360]);
      await quality.selectOption('auto');
      await expect.poll(() => resolution(firstAccount), { timeout: 15_000 }).toEqual(qualityLab ? [1920, 1080] : [640, 360]);
      if (qualityLab) {
        await expect(textStats).toHaveText(/1920x1080 .* (?:[89]|1[0-2]) fps .* kbps/, { timeout: 15_000 });
        const motionQuality = viewer.getByLabel('Screen quality for ' + secondAccount);
        await motionQuality.selectOption('saving');
        await expect.poll(() => resolution(secondAccount), { timeout: 15_000 }).toEqual([960, 540]);
        await expect(viewer.getByLabel('Screen statistics for ' + secondAccount))
          .toHaveText(/960x540.*fps.*kbps/, { timeout: 12_000 });
        expect(await resolution(firstAccount)).toEqual([1920, 1080]);
        await motionQuality.selectOption('auto');
        await expect.poll(() => resolution(secondAccount), { timeout: 15_000 }).toEqual([1920, 1080]);
      }
    } else {
      await volume.press('End');
      await expect(volume).toHaveValue('100');
      await sustainCall(peers, name, duration);
    }
    if (replacement) await exerciseLink(viewer, replacement, text, motion, page, second, windows);
    await expect(listener.getByRole('button', { name: /^Watch / })).toHaveCount(2);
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
      await viewer.getByRole('button', { name: 'Pop out ' + firstAccount }).click();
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
    }
    await page.getByRole('button', { name: 'Pause share' }).click();
    await expect(viewer.getByLabel('Screen from ' + firstAccount, { exact: true })).toHaveCount(0);
    await decodedScreen(viewer, secondAccount, 1);
    await page.getByRole('button', { name: 'Resume share' }).click();
    await decodedScreen(viewer, firstAccount, 0);
    await page.getByRole('button', { name: 'Switch source' }).click();
    await expect.poll(() => liveDisplayTracks(page)).toBe(2);
    await decodedScreen(viewer, secondAccount, 1);
    expect(await watchNewShare(viewer)).toBe(firstAccount);
    await decodedScreen(viewer, firstAccount, 2);
    await viewer.getByRole('button', { name: 'Stop watching ' + secondAccount }).click();
    await expect(viewer.getByLabel('Screen from ' + secondAccount, { exact: true })).toHaveCount(0);
    expect(await watchNewShare(viewer)).toBe(secondAccount);
    await decodedScreen(viewer, secondAccount, 1);
    if (pip) await popOutFirst();
    await page.getByRole('button', { name: 'Leave voice' }).click();
    await expect.poll(() => liveMics(page)).toBe(0);
    await expect.poll(() => liveDisplayTracks(page)).toBe(0);
    if (pip) await expectInline();
    await expect(viewer.getByLabel('Screen from ' + firstAccount, { exact: true })).toHaveCount(0);
    await decodedScreen(viewer, secondAccount, 1);
    await second.getByRole('button', { name: 'Stop sharing' }).click();
    await expect.poll(() => liveDisplayTracks(second)).toBe(0);
    await expect(viewer.getByLabel('Screen from ' + secondAccount, { exact: true })).toHaveCount(0);
    await expect(second.getByText('Microphone on', { exact: true })).toBeVisible();
    await Promise.all(peers.slice(1).map(async user => {
      await expect(user.getByRole('slider', { name: /Volume for/ })).toHaveCount(8);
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
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  const join = group.getByRole('button', { name: /Join voice.*Lounge/ });
  await join.click();
  await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
  await expect.poll(() => liveMics(page)).toBe(1);
  hold = true;
  await page.getByRole('button', { name: 'Refresh', exact: true }).click();
  await expect.poll(() => typeof release).toBe('function');
  await expect.poll(() => liveMics(page), { timeout: 5000 }).toBe(0);
  expect(leaves).toBe(0);
  release!();
  await expect(join).toBeEnabled();
  expect(leaves).toBe(1);
  expect(await liveMics(page)).toBe(0);
});

test('switching channel releases the microphone and requires a fresh unmute', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_VOICE !== '1', 'Requires the isolated voice lab');
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByLabel('New channel').fill('Study');
  await group.getByRole('combobox', { name: 'Type' }).selectOption('voice');
  await group.getByRole('button', { name: 'Add channel' }).click();
  await expect(group.getByText('Study', { exact: true })).toBeVisible();
  await group.getByRole('button', { name: /Join voice.*Lounge/ }).click();
  await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
  await expect.poll(() => liveMics(page)).toBe(1);
  await group.getByRole('button', { name: /Switch voice.*Study/ }).click();
  await expect(page.getByText('Voice connected', { exact: true })).toBeVisible();
  await expect(group.getByRole('button', { name: /Switch voice.*Lounge/ })).toBeVisible();
  await expect.poll(() => liveMics(page)).toBe(0);
  await page.getByRole('button', { name: 'Leave voice' }).click();
  await expect(page.getByRole('region', { name: 'Voice session' })).toHaveCount(0);
});

async function enterSwitchLab(page: Page) {
  await observeVoice(page);
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByLabel('New channel').fill('Study');
  await group.getByRole('combobox', { name: 'Type' }).selectOption('voice');
  await group.getByRole('button', { name: 'Add channel' }).click();
  await expect(group.getByText('Study', { exact: true })).toBeVisible();
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const invitation = await page.locator('[role=status] input[readonly]').inputValue();
  await group.getByRole('button', { name: /Join voice.*Lounge/ }).click();
  await expect(page.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
  return { group, invitation, name };
}

async function switchAndRemove(page: Page, group: ReturnType<Page['getByRole']>,
  native: ReturnType<typeof startVoicePeer>, initial: 'Study' | 'Lounge', switches: number) {
  const { peer, read, wait } = native;
  const remoteVolume = page.getByRole('slider', { name: /Volume for/ });
  // Exercise overlapping teardown and rejoin with live audio in both
  // directions. Each switch must retire the old seat and microphone.
  const destinations = initial === 'Study' ? ['Lounge', 'Study'] : ['Study', 'Lounge'];
  for (let index = 0; index < switches; index++) {
    const destination = destinations[index % 2];
    await test.step('Live switch ' + (index + 1) + ' to ' + destination, async () => {
      const moving = read().length;
      peer.stdin.write(destination + '\n');
      await wait('Switching', moving);
      await wait('Connected', moving);
      await expect(remoteVolume).toHaveCount(0);
      await group.getByRole('button', { name: new RegExp('Switch voice.*' + destination) }).click();
      await expect(remoteVolume).toHaveCount(1, { timeout: 12_000 });
      await page.waitForTimeout(900);
      expect(read().slice(moving)).not.toContain('Publishing');
      expect(await liveMics(page)).toBe(0);
      expect(await receivedEnergy(page)).toBe(0);
      const fresh = read().length;
      peer.stdin.write('speak\n');
      await wait('Publishing', fresh);
      await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(0);
      const listening = read().length;
      await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
      await wait('Audio', listening);
    });
  }
  await removeNative(page, group, native);
}

async function removeNative(page: Page, group: ReturnType<Page['getByRole']>, native: ReturnType<typeof startVoicePeer>) {
  await page.getByRole('button', { name: 'Refresh', exact: true }).click();
  page.once('dialog', dialog => dialog.accept());
  await group.getByRole('button', { name: 'Ban', exact: true }).click();
  await expect(group.getByRole('button', { name: 'Unban' })).toBeVisible();
  await native.wait('Ended');
  await native.finish();
  await expect(page.getByRole('slider', { name: /Volume for/ })).toHaveCount(0);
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
  const { group, invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  const { peer, read, wait } = native;
  try {
    peer.stdin.write(invitation + '\n');
    await wait('Connected');
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    await wait('Audio');
    const motion = profile === 'motion';
    await installDisplay(page, motion ? 'lime' : 'red');
    await page.getByRole('combobox', { name: 'Next capture' }).selectOption(profile);
    await page.getByRole('checkbox', { name: 'Include computer audio' }).check();
    await page.getByRole('button', { name: 'Share screen', exact: true }).click();
    await wait('Screen available');
    peer.stdin.write('watch\n');
    await Promise.all([wait(motion ? 'Green frame' : 'Red frame'), wait('ScreenSound')]);
    const cycles = process.env.CLARITY_VOICE_RESUME_STRESS === '1' ? 24 : 8;
    for (let cycle = 1; cycle <= cycles; cycle++) {
      await test.step('Resume ' + cycle, async () => {
        const pause = read().length;
        await page.getByRole('button', { name: 'Pause share' }).click();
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
        await page.getByRole('button', { name: 'Resume share' }).click();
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
    await page.getByRole('button', { name: 'Stop sharing' }).click();
    await expect.poll(() => liveDisplayTracks(page)).toBe(0);
    await removeNative(page, group, native);
  } finally {
    native.close();
  }
});

test('isolated native channel switches with live audio', async ({ page }) => {
  test.skip(process.env.CLARITY_TEST_SWITCH_ONLY !== '1', 'Requires the isolated --switch-only lab');
  test.setTimeout(100_000);
  const { group, invitation } = await enterSwitchLab(page);
  const native = startVoicePeer('', false);
  try {
    native.peer.stdin.write(invitation + '\n');
    await native.wait('Connected');
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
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
    await switchAndRemove(page, group, native, 'Lounge', 9);
  } finally {
    native.close();
  }
});

test('native voice peer and browser exchange audio, recover muted and enforce removal', async ({ page, browser, baseURL }) => {
  test.skip(process.env.CLARITY_VOICE_NATIVE !== '1', 'Requires the synthetic GStreamer voice peer');
  test.setTimeout(170_000);
  const { group, invitation, name } = await enterSwitchLab(page);
  await group.getByRole('button', { name: 'Open general' }).click();
  const chat = group.getByRole('region', { name: 'Messages in general' });
  await chat.getByRole('textbox').fill('Browser ready');
  await chat.getByRole('button', { name: 'Send', exact: true }).click();
  await expect(chat.getByText('Browser ready')).toBeVisible();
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
    const codec = read().slice(mark).includes('Sharing(Live(H264))') ? 'H264' : 'VP8';
    if (command === 'share') expect(codec).toBe('VP8');
    else if (process.env.CLARITY_EXPECT_H264 === '1') expect(codec).toBe('H264');
    const account = await watchNewShare(page);
    const video = page.getByLabel('Screen from ' + account, { exact: true });
    const frames = () => video.evaluate((v: HTMLVideoElement) => v.getVideoPlaybackQuality().totalVideoFrames);
    await expect(video).toBeVisible();
    await expect.poll(frames, { timeout: 12_000 }).toBeGreaterThan(2);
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
      const volume = page.getByRole('slider', { name: 'Screen volume for ' + account });
      const speech = page.getByRole('slider', { name: 'Volume for ' + account, exact: true });
      const before = await speech.inputValue();
      // The synthetic microphone is 440 Hz and the selected app is 880 Hz.
      await expect.poll(audible, { timeout: 10_000, message: 'Expected decoded native app audio' }).toBe(true);
      if (command === 'picker') await expectIsolated();
      await volume.press('Home');
      await expect(volume).toHaveValue('0');
      await expect.poll(audible).toBe(false);
      await expectMic();
      await expect(speech).toHaveValue(before);
      await volume.press('End');
      await expect.poll(audible).toBe(true);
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
    await expect(page.getByRole('button', { name: /^Watch / })).toHaveCount(0);
    if (withAudio) {
      await expect.poll(audible).toBe(false);
      await expectMic();
    }
    expect(read().slice(mark)).not.toContain('Recovering');
  };
  try {
    peer.stdin.write(invitation + '\n');
    await wait('Connected');
    await expect(chat.getByText('Native ready')).toBeVisible({ timeout: 12_000 });
    peer.stdin.write('edit\n');
    await expect(chat.getByText('Native updated')).toBeVisible({ timeout: 12_000 });
    await expect(chat.getByText('Native ready')).toHaveCount(0);
    peer.stdin.write('delete\n');
    await expect(chat.getByText('Native updated')).toHaveCount(0, { timeout: 12_000 });
    await expect(chat.getByText('Browser ready')).toBeVisible();
    const picture = await page.evaluate(() => {
      const canvas = document.createElement('canvas');
      canvas.width = 640;
      canvas.height = 360;
      const pen = canvas.getContext('2d')!;
      pen.fillStyle = 'teal';
      pen.fillRect(0, 0, 640, 360);
      return canvas.toDataURL();
    });
    await chat.getByLabel('Choose attachment').setInputFiles({
      name: 'browser.png', mimeType: 'image/png', buffer: Buffer.from(picture.split(',')[1]!, 'base64'),
    });
    await chat.getByRole('button', { name: 'Send file' }).click();
    await expect(chat.getByText('File shared')).toBeVisible();
    peer.stdin.write('files\n');
    await wait('Files exchanged');
    const nativeFile = chat.getByRole('listitem').filter({ hasText: 'native.txt' });
    await expect(nativeFile).toHaveCount(1, { timeout: 12_000 });
    const saving = page.waitForEvent('download', { timeout: 12_000 });
    await nativeFile.getByRole('button', { name: 'Download' }).click();
    const saved = await saving;
    const output: Buffer[] = [];
    for await (const chunk of await saved.createReadStream()) output.push(chunk as Buffer);
    expect(Buffer.concat(output).equals(Buffer.alloc(8193, 'n'))).toBe(true);
    await saved.delete();
    await chat.getByRole('button', { name: 'Close chat' }).click();
    const inbox = page.getByRole('region', { name: 'Direct messages', exact: true });
    await inbox.getByRole('button', { name: 'Accept DM' }).click();
    await inbox.getByRole('button', { name: 'Open DM' }).click();
    await inbox.getByRole('textbox').fill('Private browser note');
    await inbox.getByRole('combobox', { name: 'Mention', exact: true }).selectOption({ index: 1 });
    await inbox.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(inbox.getByText('Private browser note')).toBeVisible();
    await inbox.locator('details.groups-reactions summary').click();
    const celebrate = inbox.getByRole('button', { name: 'celebrate', exact: true });
    await celebrate.click();
    await expect(celebrate).toHaveAttribute('aria-pressed', 'true');
    peer.stdin.write('direct\n');
    await expect(inbox.getByText('Private native reply')).toBeVisible({ timeout: 12_000 });
    await expect(inbox.locator('blockquote')).toContainText('Private browser note');
    await expect(inbox.getByText('Mentioned you')).toBeVisible();
    await inbox.getByRole('button', { name: 'Close chat' }).click();
    page.once('dialog', dialog => dialog.accept());
    await inbox.getByRole('button', { name: 'End DM' }).click();
    await expect(inbox.getByRole('button', { name: 'End DM' })).toHaveCount(0);
    peer.stdin.write('archive\n');
    await wait('Archive cleared');
    // Exceed both the first signaling heartbeat deadline and the lab's
    // initial TURN lifetime before starting native capture.
    await page.waitForTimeout(21_000);
    await nativeScreen('motion');
    await nativeScreen('share');
    await nativeScreen('motion');
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    await wait('Audio');
    await wait('RemoteMic Open');
    await installDisplay(page, 'red');
    await page.getByRole('checkbox', { name: 'Include computer audio' }).check();
    const shareMark = read().length;
    await page.getByRole('button', { name: 'Share screen', exact: true }).click();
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
    await page.getByRole('button', { name: 'Pause share' }).click();
    await wait('Screen paused', pauseMark);
    await verifySilence('ScreenSound', 'Audio');
    const resumeMark = read().length;
    await page.getByRole('button', { name: 'Resume share' }).click();
    await Promise.all([
      wait('Watching screen', resumeMark),
      wait('Red frame', resumeMark),
      wait('ScreenSound', resumeMark),
    ]);
    const switchMark = read().length;
    await page.getByRole('button', { name: 'Switch source' }).click();
    await wait('Screen available', switchMark);
    expect(read()).not.toContain('Blue frame');
    peer.stdin.write('watch\n');
    await wait('Blue frame');
    await wait('ScreenSound', read().length);
    const other = await browser.newPage({ baseURL });
    try {
      await group.getByRole('button', { name: 'Create invitation' }).click();
      const token = await page.locator('[role=status] input[readonly]').inputValue();
      await other.goto('/onboarding');
      await other.getByRole('button', { name: 'Create my identity' }).click();
      await expect(other).toHaveURL('/');
      await other.goto('/groups');
      await other.getByLabel('Invitation code', { exact: true }).fill(token);
      await other.getByRole('button', { name: 'Join group' }).click();
      const otherGroup = other.getByRole('region', { name });
      await otherGroup.getByRole('button', { name: /Join voice.*Lounge/ }).click();
      await expect(other.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
      await installDisplay(other, 'lime');
      const secondMark = read().length;
      await other.getByRole('button', { name: 'Share screen', exact: true }).click();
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
      await other.getByRole('button', { name: 'Leave voice' }).click();
      other.once('dialog', dialog => dialog.accept());
      await otherGroup.getByRole('button', { name: 'Leave group' }).click();
      await expect(otherGroup).toHaveCount(0);
    } finally {
      await other.close();
    }
    const stopMark = read().length;
    await page.getByRole('button', { name: 'Stop sharing' }).click();
    await wait('Screen absent', stopMark);
    await wait('Audio', read().length);
    expect(read()).not.toContain('Recovering');
    const mutedAt = read().length;
    await page.getByRole('button', { name: 'Mute microphone', exact: true }).click();
    await wait('RemoteMic Silent', mutedAt);
    // Drain buffered playout and prove the muted browser sends no audible input.
    await page.waitForTimeout(500);
    const mutedPlaybackStart = read().length;
    await page.waitForTimeout(700);
    expect(read().slice(mutedPlaybackStart)).not.toContain('Audio');
    const reopenedAt = read().length;
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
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
    const remoteMuted = group.locator('span').filter({ hasText: /^Muted$/u });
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
    const remoteVolume = page.getByRole('slider', { name: /Volume for/ });
    await expect(remoteVolume).toHaveCount(0);
    await expect(page.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
    await expect(group.getByRole('button', { name: /Switch voice.*Study/ })).toBeVisible();
    await group.getByRole('button', { name: /Switch voice.*Study/ }).click();
    await expect(remoteVolume).toHaveCount(1, { timeout: 12_000 });
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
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
    await switchAndRemove(page, group, native, 'Study', process.env.CLARITY_VOICE_SWITCH_STRESS === '1' ? 9 : 3);
  } finally {
    close();
  }
});

test('direct chat needs consent, survives offline delivery and closes on either block', async ({ page, browser, baseURL }) => {
  test.setTimeout(45_000);
  await openCreator(page);
  const name = randomUUID();
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
  const friend = await browser.newPage({ baseURL });
  const inbox = (user: Page) => user.getByRole('region', { name: 'Direct messages', exact: true });
  const sender = inbox(page);
  const recipient = inbox(friend);
  try {
    await friend.goto('/onboarding');
    await friend.getByRole('button', { name: 'Create my identity' }).click();
    await expect(friend).toHaveURL('/');
    await friend.goto('/groups');
    await friend.getByLabel('Invitation code', { exact: true }).fill(token);
    await friend.getByRole('button', { name: 'Join group' }).click();
    await group.getByRole('button', { name: 'Request DM' }).click();
    await expect(sender.getByText('Request sent')).toBeVisible();
    const shortcuts = friend.getByRole('navigation', { name: 'Group shortcuts' });
    await shortcuts.getByRole('button', { name: / · Request$/u }).click();
    await expect(recipient.getByRole('button', { name: 'Accept DM' })).toBeVisible();
    await expect(sender.getByRole('textbox')).toHaveCount(0);
    await recipient.getByRole('button', { name: 'Decline DM' }).click();
    await group.getByRole('button', { name: 'Request DM' }).click();
    await recipient.getByRole('button', { name: 'Accept DM' }).click();
    await expect(recipient.getByRole('button', { name: 'Open DM' })).toBeVisible();
    const preference = recipient.getByRole('combobox', { name: 'Notifications' });
    await preference.selectOption('mentions');
    await expect(preference).toHaveValue('mentions');
    await friend.goto('about:blank');
    await sender.getByRole('button', { name: 'Open DM' }).click();
    const draft = sender.getByRole('textbox');
    await draft.fill('Just us ' + randomUUID());
    await sender.getByRole('combobox', { name: 'Mention', exact: true }).selectOption({ index: 1 });
    await expect(draft).toHaveValue(/@clr-/u);
    const body = (await draft.inputValue()).trim();
    await sender.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(sender.getByText(body)).toBeVisible();
    await friend.goto('/groups');
    await expect(recipient.getByText('1 unread')).toBeVisible();
    await expect(preference).toHaveValue('mentions');
    await expect(recipient.getByText('1 mention', { exact: true })).toBeVisible();
    const notices = friend.getByRole('navigation', { name: 'Conversation notifications' });
    await expect(notices.getByRole('link')).toHaveCount(1);
    await expect(notices).not.toContainText(body);
    await preference.selectOption('muted');
    await expect(notices.getByRole('link')).toHaveCount(0);
    await expect(recipient.getByText('1 unread')).toBeVisible();
    await shortcuts.getByRole('button', { name: /1 unread · 1 mention/u }).click();
    await expect(recipient.getByText(body)).toBeVisible();
    await expect(recipient.getByText('Mentioned you')).toBeVisible();
    friend.once('dialog', dialog => dialog.accept());
    await recipient.getByRole('button', { name: 'Block', exact: true }).click();
    await expect(recipient.getByText(body)).toHaveCount(0);
    await expect(shortcuts.getByText('Direct messages')).toHaveCount(0);
    await expect(sender.getByText(body)).toHaveCount(0);
    await expect(group.getByRole('button', { name: 'Open general' })).toBeVisible();
    await page.reload();
    await expect(group).toBeVisible();
    await expect(sender.getByRole('button', { name: 'Open DM' })).toHaveCount(0);
    friend.once('dialog', dialog => dialog.accept());
    await friend.getByRole('button', { name: 'Unblock', exact: true }).first().click();
    await sender.getByRole('button', { name: 'Open DM' }).click();
    await recipient.getByRole('button', { name: 'Open DM' }).click();
    await expect(recipient.getByText(body)).toBeVisible();
    await recipient.getByRole('textbox').fill('private unfinished draft');
    page.once('dialog', dialog => dialog.accept());
    await sender.getByRole('button', { name: 'End DM' }).click();
    await expect(sender.getByText(body)).toHaveCount(0);
    await expect(recipient.getByRole('button', { name: 'Open archive' })).toBeVisible();
    await expect(recipient.getByRole('textbox')).toHaveCount(0);
    await expect(recipient.getByText(body)).toHaveCount(0);
    await recipient.getByRole('button', { name: 'Open archive' }).click();
    await expect(recipient.getByText(body)).toBeVisible();
    await expect(recipient.getByRole('textbox')).toHaveCount(0);
    await expect(preference).toHaveCount(0);
    await group.getByRole('button', { name: 'Request DM' }).click();
    await recipient.getByRole('button', { name: 'Accept DM' }).click();
    await recipient.getByRole('button', { name: 'Open DM' }).click();
    await expect(recipient.getByRole('textbox')).toHaveValue('');
    await expect(recipient.getByText(body)).toHaveCount(0);
    await expect(recipient.getByText('No messages on this page.')).toBeVisible();
    friend.once('dialog', dialog => dialog.accept());
    await recipient.getByRole('button', { name: 'Erase archive' }).click();
    await expect(recipient.getByText('Read-only archive')).toHaveCount(0);
    await friend.reload();
    await expect(recipient.getByRole('button', { name: 'Open DM' })).toBeVisible();
    await expect(recipient.getByRole('button', { name: 'Open archive' })).toHaveCount(0);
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
  await page.getByLabel('Group name', { exact: true }).first().fill(name);
  await page.getByRole('button', { name: 'Create group' }).click();
  const group = page.getByRole('region', { name });
  await group.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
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
    await phone.goto('/onboarding');
    await phone.getByRole('button', { name: 'Create my identity' }).tap();
    await expect(phone).toHaveURL('/');
    await phone.goto('/groups');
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
    await phone.getByLabel('Invitation code', { exact: true }).fill(token);
    await phone.getByRole('button', { name: 'Join group' }).tap();
    const { sinks } = await observeSinks(phone);
    const member = phone.getByRole('region', { name });
    await phone.evaluate(() => {
      Object.defineProperty(document, 'hasFocus', { configurable: true, value: () => false });
    });
    await member.getByRole('button', { name: 'Open general' }).tap();
    await group.getByRole('button', { name: 'Open general' }).click();
    const chat = group.getByRole('region', { name: 'Messages in general' });
    // Suspend only this renderer's JavaScript while the other device posts.
    // Playwright keeps foreground pages active even during simulated tab changes.
    const lifecycle = await phone.context().newCDPSession(phone);
    try {
      await lifecycle.send('Debugger.enable');
      const paused = new Promise<void>(resolve => lifecycle.once('Debugger.paused', () => resolve()));
      await lifecycle.send('Debugger.pause');
      await paused;
      await chat.getByRole('textbox').fill('Game starts at seven');
      await chat.getByRole('button', { name: 'Send', exact: true }).click();
      await expect(chat.getByText('Game starts at seven')).toBeVisible();
      await lifecycle.send('Debugger.resume');
    } finally {
      await lifecycle.detach();
    }
    const messages = member.getByRole('region', { name: 'Messages in general' });
    await expect(messages.getByText('Game starts at seven')).toBeVisible({ timeout: 12_000 });
    const unread = messages.getByRole('separator', { name: 'New messages' });
    await expect(unread).toBeVisible();
    const zoom = await phone.context().newCDPSession(phone);
    try {
      await zoom.send('Emulation.setPageScaleFactor', { pageScaleFactor: 1.6 });
      const marker = messages.locator('.groups-read-boundary');
      await marker.evaluate(node => window.scrollBy(0, node.getBoundingClientRect().top - 640));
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
      await expect(unread).toHaveCount(0);
    } finally {
      await zoom.detach();
    }
    await messages.getByRole('searchbox').fill('starts');
    await messages.getByRole('button', { name: 'Search', exact: true }).tap();
    await expect(messages.getByText('Results for', { exact: false })).toBeVisible();
    await expect(messages.getByText('Game starts at seven')).toBeVisible();
    await group.getByRole('button', { name: /Join voice.*Lounge/ }).click();
    await microphone('denied');
    await member.getByRole('button', { name: /Join voice.*Lounge/ }).tap();
    await expect(phone.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
    expect(await liveMics(phone)).toBe(0);
    await expect(phone.getByRole('button', { name: 'Share screen' })).toHaveCount(0);
    await phone.getByText('Audio devices', { exact: true }).tap();
    await expect(phone.getByText('This browser uses the system audio output.')).toBeVisible();
    await page.getByRole('button', { name: 'Unmute microphone', exact: true }).click();
    await expect.poll(() => receivedEnergy(phone), { timeout: 10_000 }).toBeGreaterThan(0);
    const unmute = phone.getByRole('button', { name: 'Unmute microphone', exact: true });
    expect(await requests.jsonValue()).toEqual({ attempts: 0, denials: 0 });
    await unmute.tap();
    await expect(phone.getByText(/Microphone unavailable/)).toBeVisible();
    expect(await requests.jsonValue()).toEqual({ attempts: 1, denials: 1 });
    const listening = await recoveryCounts(phone);
    expect(listening.captures).toBe(0);
    const whileDenied = await receivedEnergy(phone);
    await expect.poll(() => receivedEnergy(phone)).toBeGreaterThan(whileDenied);
    expect(await receivedEnergy(page)).toBe(0);
    await microphone('granted');
    await expect(unmute).toBeVisible();
    expect(await recoveryCounts(phone)).toEqual(listening);
    expect(await requests.jsonValue()).toEqual({ attempts: 1, denials: 1 });
    await installDisplay(page, 'red');
    await page.getByRole('checkbox', { name: 'Include computer audio' }).check();
    await page.getByRole('button', { name: 'Share screen', exact: true }).click();
    const watch = phone.getByRole('button', { name: /^Watch / });
    const presenter = (await watch.innerText()).slice('Watch '.length);
    await watch.tap();
    await decodedScreen(phone, presenter, 0);
    const video = phone.locator('video[aria-label^="Screen from"]');
    const fits = async () => {
      await video.scrollIntoViewIfNeeded();
      expect(await video.evaluate(v => {
        const rect = v.getBoundingClientRect();
        return rect.left >= 0 && rect.right <= innerWidth && rect.width >= innerWidth * 0.65;
      })).toBe(true);
      expect(await phone.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(phone.viewportSize()!.width);
    };
    await fits();
    await phone.setViewportSize({ width: 800, height: 360 });
    await fits();
    const expand = phone.getByRole('button', { name: 'Expand screen from ' + presenter });
    await expand.tap();
    const modal = phone.getByRole('dialog', { name: 'Watching ' + presenter });
    const large = modal.locator('video');
    await expect.poll(() => large.evaluate((v: HTMLVideoElement) => v.readyState)).toBeGreaterThan(1);
    expect(await large.evaluate(v => v.getBoundingClientRect().width)).toBeGreaterThanOrEqual(780);
    await expect(modal.getByRole('button', { name: 'Back to call' })).toBeInViewport();
    await modal.getByRole('button', { name: 'Back to call' }).tap();
    await expect(modal).toHaveCount(0);
    await expect.poll(() => phone.locator('.groups-expanded video').evaluate((v: HTMLVideoElement) => v.srcObject === null)).toBe(true);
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
    await unmute.tap();
    await expect(phone.getByRole('button', { name: 'Cancel microphone' })).toBeVisible();
    await phone.evaluate(() => {
      Object.defineProperty(document, 'hidden', { configurable: true, value: true });
      document.dispatchEvent(new Event('visibilitychange'));
      window.dispatchEvent(new Event('grant-test'));
    });
    await expect(unmute).toBeVisible();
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
    const retry = phone.getByRole('button', { name: 'Enable voice playback' });
    await expect(retry).toBeVisible();
    expect(await playing()).toBe(1);
    await retry.tap();
    await expect.poll(playing).toBe(2);
    expect(await healthy.evaluate(stats => stats.restarts)).toBe(0);
    await healthy.dispose();
    await decodedScreen(phone, presenter, 0);
    const input = phone.getByRole('combobox', { name: 'Microphone', exact: true });
    await input.selectOption({ index: 1 });
    await unmute.tap();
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
    await expect(input.locator('option:checked')).toHaveText('Selected microphone unavailable');
    await input.selectOption({ value: '' });
    await expect(input.locator('option:checked')).toHaveText('System default');
    await restoreInputs.evaluate(restore => restore());
    await restoreInputs.dispose();
    expect(await liveMics(phone)).toBe(0);
    await unmute.tap();
    await expect.poll(() => liveMics(phone)).toBe(1);
    await microphone('denied');
    await expect.poll(() => liveMics(phone)).toBe(0);
    await expect(unmute).toBeVisible();
    const revoked = await recoveryCounts(phone);
    const stopped = await requests.jsonValue();
    await microphone('granted');
    const beforeRestore = await receivedEnergy(phone);
    await expect.poll(() => receivedEnergy(phone)).toBeGreaterThan(beforeRestore);
    expect(await recoveryCounts(phone)).toEqual(revoked);
    expect(await requests.jsonValue()).toEqual(stopped);
    const previousSpeech = await receivedEnergy(page);
    await unmute.tap();
    await expect.poll(() => liveMics(phone)).toBe(1);
    await expect.poll(() => receivedEnergy(page), { timeout: 10_000 }).toBeGreaterThan(previousSpeech);
    await expand.tap();
    await expect(modal).toBeVisible();
    const before = await dropSignaling(phone, true);
    await expect.poll(() => liveMics(phone)).toBe(0);
    await expect(modal).toHaveCount(0);
    await expect.poll(async () => (await recoveryCounts(phone)).peers, { timeout: 20_000 }).toBeGreaterThan(before.peers);
    await expect(phone.getByText('Voice connected', { exact: true })).toBeVisible({ timeout: 12_000 });
    await expect(unmute).toBeVisible();
    expect((await recoveryCounts(phone)).captures).toBe(before.captures);
    await expect(video).toHaveCount(0);
    const toggle = phone.getByRole('checkbox', { name: 'Push to talk' });
    await toggle.tap();
    const hold = phone.getByRole('button', { name: 'Hold to talk' });
    await toggle.focus();
    await phone.keyboard.down('v');
    await expect.poll(() => liveMics(phone)).toBe(1);
    await phone.getByLabel('Invitation code').focus();
    await expect.poll(() => liveMics(phone)).toBe(0);
    const released = await recoveryCounts(phone);
    await toggle.focus();
    await phone.keyboard.down('v'); // repeat while still physically held
    await phone.keyboard.up('v');
    await toggle.evaluate(el => el.addEventListener('keyup', event => event.stopPropagation(), { once: true }));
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
    await hold.scrollIntoViewIfNeeded();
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
    await phone.getByRole('button', { name: 'Leave voice' }).tap();
    await expect.poll(() => liveMics(phone)).toBe(0);
    await expect(video).toHaveCount(0);
  } finally {
    await browser.close();
  }
});
