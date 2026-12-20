import { expect, test, type Page } from '@playwright/test';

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
  await openCreator(page);
  await page.getByLabel('Group name', { exact: true }).first().fill('Game night');
  await page.getByRole('button', { name: 'Create group' }).click();
  await page.getByLabel('New channel').fill('weekend');
  await page.getByRole('button', { name: 'Add channel' }).click();
  await page.getByRole('button', { name: 'Create invitation' }).click();
  const token = await page.locator('[role=status] input[readonly]').inputValue();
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
    await page.getByRole('button', { name: 'Refresh' }).click();
    page.once('dialog', dialog => dialog.accept());
    await page.getByRole('button', { name: 'Ban', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Unban' })).toBeVisible();
    await friend.getByRole('button', { name: 'Refresh' }).click();
    await expect(friend.getByText('Your groups (0)')).toBeVisible();
  } finally {
    await friend.close();
  }
});

test('link a second signing key, reconnect and revoke it', async ({ page, browser, baseURL }) => {
  await openCreator(page);
  await page.getByLabel('Group name', { exact: true }).first().fill('Two devices');
  await page.getByRole('button', { name: 'Create group' }).click();
  await expect(page.getByRole('heading', { name: 'Two devices' })).toBeVisible();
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
    const group = other.getByRole('heading', { name: 'Two devices' });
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
