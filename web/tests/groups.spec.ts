import { expect, test } from '@playwright/test';

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off' });

test('create a group, join from another profile and revoke live access', async ({ page, browser, baseURL }) => {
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
  await page.getByLabel('Group name').fill('Game night');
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
