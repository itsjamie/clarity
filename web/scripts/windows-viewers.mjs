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
const checkAudio = process.argv.includes('--audio');
const browser = await chromium.launch({
  channel: 'msedge', headless: true,
  args: checkAudio ? ['--mute-audio', '--autoplay-policy=no-user-gesture-required'] : [],
});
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
// Only for the packaged presenter's 440 Hz synthetic tone. The silent audio
// context samples decoded PCM without routing it to a physical output.
async function sampleAudio(page) {
  return page.evaluate(async () => {
    const track = document.querySelector('video').srcObject.getAudioTracks()[0];
    if (!track) throw new Error('Missing WebRTC audio track');
    const context = new AudioContext({ sampleRate: 48000, sinkId: { type: 'none' } });
    try {
      const source = context.createMediaStreamSource(new MediaStream([track]));
      const analyser = context.createAnalyser();
      analyser.fftSize = 4096;
      const silent = context.createGain();
      silent.gain.value = 0;
      source.connect(analyser).connect(silent).connect(context.destination);
      await context.resume();
      const samples = new Float32Array(analyser.fftSize);
      const result = { windows: 0, weak: 0, noisy: 0, peak: 0, worstDifference: 0 };
      await new Promise(resolve => setTimeout(resolve, 350));
      for (let i = 0; i < 100; i++) {
        await new Promise(resolve => setTimeout(resolve, 80));
        analyser.getFloatTimeDomainData(samples);
        let energy = 0;
        let difference = 0;
        for (let j = 0; j < samples.length; j++) {
          const value = samples[j];
          if (!Number.isFinite(value)) throw new Error('Non-finite audio');
          result.peak = Math.max(result.peak, Math.abs(value));
          energy += value * value;
          if (j) difference += (value - samples[j - 1]) ** 2;
        }
        const noise = Math.sqrt(difference / samples.length);
        result.windows++;
        if (Math.sqrt(energy / samples.length) < 0.012) result.weak++;
        if (noise > 0.012) result.noisy++;
        result.worstDifference = Math.max(result.worstDifference, noise);
      }
      for (const peer of window.testPeers) {
        for (const row of (await peer.getStats()).values()) {
          if (row.type !== 'inbound-rtp' || row.kind !== 'audio') continue;
          return { ...result, packetsReceived: row.packetsReceived, packetsLost: row.packetsLost,
            concealedSamples: row.concealedSamples, jitter: row.jitter };
        }
      }
      throw new Error('Missing inbound audio statistics');
    } finally {
      await context.close();
    }
  });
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
    const [audio] = await Promise.all([
      checkAudio ? Promise.all(pages.map(sampleAudio)) : undefined,
      delay(10000),
    ]);
    if (audio) console.log('Audio samples', JSON.stringify(audio));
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
    results.push({ count, viewers, presenterCpuPercent, audio });
    await writeFile(join(output, 'results.json'), JSON.stringify(results, null, 2));
    if (audio?.some(row => row.noisy || row.weak > 1 || row.peak > 0.2)) {
      throw new Error('Decoded synthetic audio is noisy, missing or spiking.');
    }
  }
} finally { await browser.close(); }
