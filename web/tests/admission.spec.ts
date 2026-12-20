import { chromium, expect, test as base, type Page } from '@playwright/test';

// Test every engine as a viewer. Some WebKit builds lack the screen capture
// API, so a separate Chromium presenter owns the room for that project.
const test = base.extend<{ presenter: Page }>({
  presenter: async ({ page, browserName, baseURL }, runTest) => {
    if (browserName !== 'webkit') return runTest(page);
    const host = await chromium.launch();
    try {
      await runTest(await host.newPage({ baseURL }));
    } finally {
      await host.close();
    }
  },
});

test('removes the invitation fragment and handles denied or unsupported admission', async ({ browser, presenter: page, baseURL }) => {
  await page.goto('/welcome');
  await page.getByRole('button', { name: /Ask me first/u }).click();
  await page.getByRole('button', { name: 'Open room' }).click();
  await expect(page.getByText('Ready to share', { exact: true })).toBeVisible();
  const invite = await page.evaluate(() => {
    const id = location.pathname.split('/').at(-1);
    return sessionStorage.getItem(`clarity:room:${id}:viewer-url`);
  });
  if (!invite || !baseURL) throw new Error('Room invitation or base URL missing');
  const target = new URL(invite);
  target.host = new URL(baseURL).host;
  expect(target.hash.length).toBeGreaterThan(20);
  const viewer = await browser.newPage();
  try {
    await viewer.goto(target.href);
    await expect(viewer).not.toHaveURL(/#/u);
    await viewer.getByLabel('Display name optional').fill('Guest');
    await viewer.getByRole('button', { name: 'Join room' }).click();
    if (browser.browserType().name() === 'webkit' && await viewer.evaluate(() =>
      typeof MediaStream === 'undefined' || typeof RTCPeerConnection === 'undefined')) {
      test.info().annotations.push({ type: 'coverage', description: 'WebKit lacks WebRTC. Verified unsupported viewer UI.' });
      await expect(viewer.getByText(/This browser cannot play WebRTC video/u)).toBeVisible();
      return;
    }
    await expect(viewer.getByRole('heading', { name: 'Waiting for the presenter' })).toBeVisible();
    await page.locator('.join-prompt').filter({ hasText: 'Guest' }).getByRole('button', { name: 'Deny' }).click();
    await expect(viewer.getByText('Access was not approved', { exact: true })).toBeVisible();
  } finally {
    await viewer.close();
  }
});
