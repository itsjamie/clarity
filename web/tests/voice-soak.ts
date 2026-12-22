import { expect, type Page } from '@playwright/test';
import { appendFile, readdir, stat } from 'node:fs/promises';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { setTimeout as sleep } from 'node:timers/promises';

// Keep peer identifiers in the renderer. The report contains aggregate
// counters only, never signaling, candidate addresses, names or messages.
async function sample(page: Page) {
  return page.evaluate(async () => {
    const w = window as unknown as { peers: RTCPeerConnection[]; captures: MediaStreamTrack[] };
    const audio: Record<string, number> = {};
    const video: number[] = [];
    let bytes = 0, lost = 0, packets = 0, jitter = 0, rtt = 0;
    let concealed = 0, samples = 0, frozen = 0, freezes = 0;
    for (const pc of w.peers) {
      if (pc.connectionState !== 'connected') continue;
      (await pc.getStats()).forEach((r: {
        id: string; type: string; kind?: string; framesDecoded?: number; totalAudioEnergy?: number;
        bytesReceived?: number; packetsLost?: number; packetsReceived?: number;
        jitter?: number; currentRoundTripTime?: number; nominated?: boolean;
        concealedSamples?: number; totalSamplesReceived?: number;
        freezeCount?: number; totalFreezesDuration?: number;
      }) => {
        if (r.type === 'candidate-pair' && r.nominated) rtt = Math.max(rtt, r.currentRoundTripTime ?? 0);
        if (r.type !== 'inbound-rtp') return;
        bytes += r.bytesReceived ?? 0;
        lost += r.packetsLost ?? 0;
        packets += r.packetsReceived ?? 0;
        if (r.kind === 'audio') {
          audio[r.id] = r.totalAudioEnergy ?? 0;
          jitter = Math.max(jitter, r.jitter ?? 0);
          concealed += r.concealedSamples ?? 0;
          samples += r.totalSamplesReceived ?? 0;
        } else if (r.kind === 'video') {
          video.push(r.framesDecoded ?? 0);
          frozen += r.totalFreezesDuration ?? 0;
          freezes += r.freezeCount ?? 0;
        }
      });
    }
    const screens = Array.from(document.querySelectorAll<HTMLVideoElement>('video[aria-label^="Screen from"]'),
      v => ({ width: v.videoWidth, height: v.videoHeight, frames: v.getVideoPlaybackQuality().totalVideoFrames,
        playing: !v.paused && v.readyState >= 2 }));
    return { audio, video, screens, bytes, lost, packets, jitter, rtt, concealed, samples, frozen, freezes,
      transports: w.peers.length, mics: w.captures.filter(t => t.readyState === 'live').length };
  });
}

async function resources(peers: Page[], id: string) {
  const browser = peers[0]!.context().browser()!;
  const session = await browser.newBrowserCDPSession();
  try {
    const { processInfo } = await session.send('SystemInfo.getProcessInfo');
    if (process.env.CLARITY_SOAK_REMOTE === '1') {
      return { browserCpuSeconds: processInfo.reduce((sum, p) => sum + p.cpuTime, 0) };
    }
    const pids = processInfo.map(p => p.id).filter(n => Number.isSafeInteger(n) && n > 0);
    const sfu = Number(process.env.CLARITY_SOAK_SFU_PID);
    if (!pids.length || !Number.isSafeInteger(sfu) || sfu <= 0) throw Error('Missing lab process');
    if (process.platform !== 'win32') return { browserCpuSeconds: processInfo.reduce((sum, p) => sum + p.cpuTime, 0) };
    const script = [
      'function Measure-LabProcesses($items) {',
      'if (!$items) { throw "Process unavailable" }',
      '$result = @{}',
      'foreach($field in "CPU","WorkingSet64","PrivateMemorySize64","Handles") {',
      '$result[$field] = ($items | Measure-Object -Property $field -Sum).Sum',
      '}',
      'return $result',
      '}',
      '@{',
      'app = Measure-LabProcesses (Get-Process -Name mixed-' + id + ')',
      'sfu = Measure-LabProcesses (Get-Process -Id ' + sfu + ')',
      'browser = Measure-LabProcesses (Get-Process -Id ' + pids.join(',') + ' -ErrorAction SilentlyContinue)',
      '} | ConvertTo-Json -Compress',
    ].join('\n');
    const { stdout } = await promisify(execFile)('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script],
      { windowsHide: true, timeout: 10_000 });
    return JSON.parse(stdout) as Record<string, Record<string, number>>;
  } finally {
    await session.detach();
  }
}

export async function sustainCall(peers: Page[], group: string, seconds: number) {
  const id = process.env.CLARITY_SOAK_ID!;
  if (!/^[a-f0-9]{12}$/.test(id) || peers.length !== 10) throw Error('Expected isolated ten-profile lab');
  const folder = '../target/voice-lab/mixed-' + id;
  const log = folder + '/samples.jsonl';
  const chats = await Promise.all(peers.slice(3, 5).map(async page => {
    const region = page.getByRole('region', { name: group });
    await region.getByRole('button', { name: 'Open general' }).click();
    return region.getByRole('region', { name: 'Messages in general' });
  }));
  const interval = seconds < 300 ? 10 : 60;
  let last: Awaited<ReturnType<typeof sample>>[] = [];
  let tick = 0, lastAt = 0, nextPost = 0, failures = 0, posts = 0;
  const start = performance.now();
  const wall = Date.now();
  for (;;) {
    const readings = await Promise.all(peers.map(sample));
    const at = new Date().toISOString();
    const elapsed = (performance.now() - start) / 1000;
    const delta = elapsed - lastAt;
    const sum = (key: 'lost' | 'packets' | 'bytes' | 'concealed' | 'samples' | 'frozen' | 'freezes') =>
      readings.reduce((n, r) => n + r[key], 0);
    const audioPaths = readings.map((r, i) => Object.entries(r.audio).filter(([key, energy]) =>
      energy > (last.length ? last[i]!.audio[key] ?? Infinity : 0)).length);
    const viewer = readings[2]!;
    const fps = viewer.screens.map((v, i) => last.length ? (v.frames - (last[2]?.screens[i]?.frames ?? 0)) / delta : 0);
    let healthy = readings.every((r, i) => r.mics === 1 && audioPaths[i]! === (i === 2 ? 10 : 9) &&
      (!last.length || r.transports === last[i]!.transports)) &&
      viewer.video.length === 2 && viewer.screens.length === 2 && viewer.screens.every((v, i) => v.playing && v.width === 1920 && v.height === 1080 && (!last.length || fps[i]! > 0)) &&
      delta <= interval * 2 && Math.abs((Date.now() - wall) / 1000 - elapsed) < 10;
    let messageMs: number | undefined;
    if (elapsed >= nextPost) {
      const text = 'Endurance check ' + ++posts;
      try {
        await chats[0]!.getByRole('textbox', { name: 'Message', exact: true }).fill(text, { timeout: 5000 });
        const sent = performance.now();
        await chats[0]!.getByRole('button', { name: 'Send', exact: true }).click({ timeout: 5000 });
        await expect(chats[1]!.getByText(text, { exact: true })).toBeVisible({ timeout: 15_000 });
        messageMs = Math.round(performance.now() - sent);
      } catch {
        healthy = false;
      }
      nextPost += seconds < 300 ? 20 : 300;
    }
    if (!healthy) failures++;
    const remote = process.env.CLARITY_SOAK_REMOTE === '1';
    const sizes = remote ? [] : await Promise.all((await readdir(folder)).filter(n => n.startsWith('groups.db'))
      .map(async n => (await stat(folder + '/' + n)).size));
    const row = {
      at, elapsed, healthy, failures, posts, messageMs, audioPaths,
      mics: readings.reduce((n, r) => n + r.mics, 0), screens: viewer.screens, fps,
      bytes: sum('bytes'), packets: sum('packets'), lost: sum('lost'), concealed: sum('concealed'), samples: sum('samples'),
      frozen: sum('frozen'), freezes: sum('freezes'), jitterMs: Math.max(...readings.map(r => r.jitter)) * 1000,
      rttMs: Math.max(...readings.map(r => r.rtt)) * 1000,
      dbBytes: remote ? undefined : sizes.reduce((a, b) => a + b, 0),
      resources: await resources(peers, id),
    };
    await appendFile(log, JSON.stringify(row) + '\n');
    console.log('Mixed media seconds', Math.round(elapsed), 'unhealthy samples', failures);
    if (elapsed >= seconds) break;
    last = readings;
    lastAt = elapsed;
    await sleep(Math.max(1000, 2 + (Math.min(seconds, ++tick * interval) * 1000) - (performance.now() - start)));
  }
  expect(failures, 'mixed media samples with missing delivery, unexpected recovery or suspension').toBe(0);
}
