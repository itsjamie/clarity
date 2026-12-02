// Run on the viewer machine against an open room with a 1440p scrolling-text source.
// Each browser context joins as a distinct viewer. Invitation secrets stay out of the report.
import { chromium } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import { availableParallelism } from 'node:os';
import { mkdir, writeFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const invite = process.env.CLARITY_TEST_INVITE;
if (!invite) throw new Error('Set CLARITY_TEST_INVITE to the public-access test room invitation.');
const output = resolve(process.env.CLARITY_TEST_OUTPUT ?? 'test-results/windows-viewers');
await mkdir(output, { recursive: true });
const browser = await chromium.launch({ channel: 'msedge' });
const pages = [];
function cpuSeconds() {
  const pid = process.env.CLARITY_TEST_PRESENTER_PID;
  if (!pid) return undefined;
  if (!/^\d+$/.test(pid)) throw new Error('Invalid presenter PID.');
  return Number(execFileSync('powershell.exe', ['-NoProfile', '-Command',
    '(Get-Process -Id ' + pid + ').TotalProcessorTime.TotalSeconds.ToString([cultureinfo]::InvariantCulture)'], { windowsHide: true }).toString().trim());
}
async function addViewer() {
  const page = await browser.newPage({ viewport: { width: 2560, height: 1440 } });
  await page.addInitScript(() => {
    window.testPeers = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(...args) { super(...args); window.testPeers.push(this); }
    };
  });
  await page.goto(invite);
  await page.waitForFunction(() => [...document.querySelectorAll('video')].some(video => video.videoWidth > 0), { }, { timeout: 45000 });
  return page;
}
function sample(page) {
  return page.evaluate(async () => {
    for (const peer of window.testPeers) {
      const stats = await peer.getStats();
      for (const row of stats.values()) {
        if (row.type === 'inbound-rtp' && row.kind === 'video' && row.framesDecoded) {
          return { codec: stats.get(row.codecId)?.mimeType, width: row.frameWidth, height: row.frameHeight,
            decoded: row.framesDecoded, dropped: row.framesDropped, id: row.id };
        }
      }
    }
    throw new Error('No inbound video statistics available.');
  });
}
try {
  const results = [];
  for (const count of [1, 4]) {
    while (pages.length < count) pages.push(await addViewer());
    await delay(3000);
    const before = await Promise.all(pages.map(sample));
    console.log('Sampling ' + count + ' viewer(s) for 10 seconds.');
    const startCpu = cpuSeconds();
    const start = performance.now();
    await delay(10000);
    const endCpu = cpuSeconds();
    const elapsed = (performance.now() - start) / 1000;
    const after = await Promise.all(pages.map(sample));
    const viewers = after.map((row, i) => {
      if (row.id !== before[i].id || row.decoded <= before[i].decoded) throw new Error('Viewer video stalled or restarted.');
      if (row.width !== 2560 || row.height !== 1440 || row.codec !== 'video/H264') {
        throw new Error('Expected 1440p H.264, received ' + JSON.stringify(row));
      }
      return { codec: row.codec, width: row.width, height: row.height,
        framesDecoded: row.decoded - before[i].decoded, framesDropped: row.dropped - before[i].dropped };
    });
    await pages[0].locator('video').first().screenshot({ path: join(output, count + '-viewers.png') });
    const presenterCpuPercent = startCpu === undefined ? undefined : (endCpu - startCpu) / elapsed / availableParallelism() * 100;
    results.push({ count, viewers, presenterCpuPercent });
    await writeFile(join(output, 'results.json'), JSON.stringify(results, null, 2));
  }
} finally { await browser.close(); }
