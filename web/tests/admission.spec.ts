import { chromium, expect, test as base, type Page } from '@playwright/test';

import { askToJoin, joinRequests, openRoom, stageMessage, viewerInvite } from './rooms';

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
  await openRoom(page, { askFirst: true });
  const invite = await viewerInvite(page, baseURL);
  expect(new URL(invite).hash.length).toBeGreaterThan(20);
  const viewer = await browser.newPage();
  try {
    await viewer.goto(invite);
    await expect(viewer).not.toHaveURL(/#/u);
    await askToJoin(viewer, 'Ada');
    if (browser.browserType().name() === 'webkit' && await viewer.evaluate(() =>
      typeof MediaStream === 'undefined' || typeof RTCPeerConnection === 'undefined')) {
      test.info().annotations.push({ type: 'coverage', description: 'WebKit lacks WebRTC. Verified unsupported viewer UI.' });
      await expect(stageMessage(viewer, 'This browser can’t show the screen')).toBeVisible();
      return;
    }
    await expect(stageMessage(viewer, 'Waiting to be let in')).toBeVisible();
    await expect(viewer.getByRole('button', { name: 'Cancel' })).toBeVisible();
    await joinRequests(page).getByRole('button', { name: 'Decline Ada' }).click();
    await expect(stageMessage(viewer, 'You weren’t let in')).toBeVisible();
    // No is an answer. There is no button to ask again, only the way out.
    await expect(viewer.getByRole('main').getByRole('button')).toHaveText(['Back to Home']);
    await expect(joinRequests(page)).toHaveCount(0);
  } finally {
    await viewer.close();
  }
});

test('a long name leaves both answers on the screen of a phone', async ({ browser, presenter: page, baseURL }) => {
  await openRoom(page, { askFirst: true });
  const viewer = await browser.newPage();
  try {
    await viewer.goto(await viewerInvite(page, baseURL));
    test.skip(await viewer.evaluate(() => typeof RTCPeerConnection === 'undefined' || typeof MediaStream === 'undefined'), 'Viewer requires WebRTC');
    await askToJoin(viewer, 'Donaudampfschifffahrtselektrizitätenhauptbetrieb');
    const answers = joinRequests(page).getByRole('button', { name: /Donaudampf/u });
    await expect(answers).toHaveCount(2);
    for (const width of [390, 320]) {
      await page.setViewportSize({ width, height: 640 });
      for (const answer of await answers.all()) await expect(answer).toBeInViewport({ ratio: 1 });
    }
  } finally {
    await viewer.close();
  }
});

test('a guest can cancel a pending request without creating an identity', async ({ browser, presenter: page, baseURL }) => {
  await openRoom(page, { askFirst: true });
  const invite = await viewerInvite(page, baseURL);
  const viewer = await browser.newPage();
  try {
    await viewer.goto(invite);
    test.skip(await viewer.evaluate(() => typeof RTCPeerConnection === 'undefined' || typeof MediaStream === 'undefined'), 'Viewer requires WebRTC');
    await askToJoin(viewer, 'Cancelled guest');
    const request = joinRequests(page).getByText('Cancelled guest', { exact: true });
    await expect(request).toBeVisible();
    await viewer.getByRole('button', { name: 'Cancel' }).click();
    await expect(request).toHaveCount(0);
    await expect(stageMessage(viewer, 'Waiting to be let in')).toHaveCount(0);
  } finally {
    await viewer.close();
  }
});
