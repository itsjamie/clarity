import { expect, test } from '@playwright/test';
import { composer, createGroup, messages, messageWith, openCreator, say, sendButton } from './groups-helper';

test.skip(process.env.CLARITY_TEST_GROUPS !== '1', 'Requires an isolated groups database');
test.use({ video: 'off', trace: 'off' });

test('keyboard hints lead from a multiline draft to search results and back', async ({ page }) => {
  await openCreator(page);
  await createGroup(page, 'The hill walk');
  const chat = messages(page);
  const draft = composer(chat);
  await draft.fill('Can anyone give me a lift on Saturday?');
  await expect(chat.getByText(/Enter to send · Shift\+Enter/u)).toBeVisible();
  await draft.press('Enter');
  const message = messageWith(chat, 'Saturday');
  await expect(message).toBeVisible();

  await draft.fill('I can pick you up.');
  await draft.press('Shift+Enter');
  await page.keyboard.press('Control+f');
  const search = chat.getByRole('searchbox', { name: 'Search messages' });
  await expect(search).toBeFocused();
  await search.fill('Saturday');
  await search.press('Enter');
  await expect(chat.getByText('1 match', { exact: true })).toBeVisible();
  // Leave the field through Close search and Search, then tab into the result.
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await expect(chat.getByRole('button', { name: 'Search', exact: true })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(message).toBeFocused();
  await expect(message.getByRole('button', { name: 'Show in conversation' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(draft).toBeFocused();
  await expect(draft).toHaveValue('I can pick you up.\n');
});

test.describe('Phone', () => {
  test.use({ isMobile: true, hasTouch: true, viewport: { width: 320, height: 640 } });

  test('a phone can search, read a match and keep a long reply above the keyboard', async ({ page }) => {
    await openCreator(page);
    await createGroup(page, 'Weekend hiking and camping with friends');
    const chat = messages(page);
    const draft = composer(chat);
    const message = messageWith(chat, 'Where');
    await say(chat, 'Where should we meet on Saturday for the local trail?');
    await expect(message).toBeVisible();
    await chat.getByRole('button', { name: 'Search messages' }).tap();
    await chat.getByRole('searchbox', { name: 'Search messages' }).fill('Saturday');
    await chat.getByRole('search').getByRole('button', { name: 'Search', exact: true }).tap();
    await expect(chat.getByText('1 match', { exact: true })).toBeVisible();
    await message.locator('.message__text').tap();
    const actions = message.getByRole('group', { name: 'Message actions' });
    await expect(actions).toBeInViewport({ ratio: 1 });
    for (const action of await actions.getByRole('button').all()) {
      const box = await action.boundingBox();
      expect(box?.width).toBeGreaterThanOrEqual(44);
      expect(box?.height).toBeGreaterThanOrEqual(44);
    }
    await actions.getByRole('button', { name: 'Reply', exact: true }).tap();
    await draft.fill('We usually park near the water.\n'.repeat(9) + 'Meet me there!');
    await chat.getByLabel('Choose a file').setInputFiles({ name: 'Map of the trail.txt', mimeType: 'text/plain', buffer: Buffer.from('Map') });
    await expect(chat.getByText('Map of the trail.txt')).toBeVisible();

    // As a software keyboard takes space from the bottom of the window.
    for (const height of [320, 200]) {
      await page.setViewportSize({ width: 320, height });
      await expect(draft).toBeInViewport({ ratio: 1 });
      await expect(sendButton(chat)).toBeInViewport({ ratio: 1 });
      await expect(chat.getByRole('button', { name: 'Remove file' })).toBeInViewport({ ratio: 1 });
      await expect(chat.getByRole('button', { name: 'Cancel reply' })).toBeInViewport({ ratio: 1 });
      await expect(chat.getByText(/can open the file for 7 days/u)).toBeInViewport({ ratio: 1 });
    }
    await chat.getByRole('button', { name: 'Remove file' }).tap();
    await expect(draft).toHaveAccessibleDescription(/Replying to Rowan/u);
    await expect(draft).toHaveValue(/Meet me there!$/u);
  });
});
