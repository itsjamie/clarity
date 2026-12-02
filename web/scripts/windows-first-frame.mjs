// Run from the repository root with release builds of clarity and clarity-server,
// GStreamer on PATH, and Edge installed. The local fixture uses synthetic VP8 video.
import { chromium } from '@playwright/test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';

const children = [];
function launch(name, args, env) {
  const child = spawn(path.resolve('target/release', name + '.exe'), args, {
    env: { ...process.env, ...env }, windowsHide: true, stdio: ['pipe', 'pipe', 'ignore'],
  });
  children.push(child);
  return child;
}

// All timestamps for a trial come from one viewer document's monotonic clock.
function instrument() {
  const trace = window.recoveryTrace = { auth: [], offers: [], connected: [], frames: [], sockets: [], peers: [] };
  window.WebSocket = class extends WebSocket {
    constructor(...args) {
      super(...args);
      if (new URL(this.url).pathname !== '/api/v1/ws') return;
      const entry = { socket: this, start: performance.now() };
      trace.sockets.push(entry);
      this.addEventListener('message', e => {
        const m = JSON.parse(e.data);
        if (m.type === 'signal:offer') trace.offers.push(performance.now());
        if (m.type === 'auth:succeeded') trace.auth.push({
          at: performance.now(), peer: m.peerId, resumed: entry.resume === m.requestId,
          start: entry.start, approved: m.snapshot.approvedViewers.some(v =>
            v.peerId === m.peerId && v.connected && v.viewerState === 'approved'),
        });
      });
    }
    send(data) {
      if (typeof data === 'string') {
        const msg = JSON.parse(data);
        if (msg.type === 'session:resume') trace.sockets.find(s => s.socket === this).resume = msg.requestId;
      }
      return super.send(data);
    }
  };
  window.RTCPeerConnection = class extends RTCPeerConnection {
    constructor(...args) {
      super(...args);
      trace.peers.push(this);
      this.addEventListener('connectionstatechange', () => {
        if (this.connectionState === 'connected') trace.connected.push(performance.now());
      });
    }
  };
  const observed = new WeakSet();
  new MutationObserver(() => {
    for (const v of document.querySelectorAll('video')) {
      if (observed.has(v)) continue;
      observed.add(v);
      function frame(now, meta) {
        if (meta.width && meta.height && meta.rtpTimestamp !== undefined) {
          trace.frames.push({ at: now, rtp: meta.rtpTimestamp });
        }
        v.requestVideoFrameCallback(frame);
      }
      v.requestVideoFrameCallback(frame);
    }
  }).observe(document, { childList: true, subtree: true });
}

let browser;
try {
  const probe = net.createServer();
  probe.listen(0, '127.0.0.1');
  await once(probe, 'listening');
  const address = '127.0.0.1:' + probe.address().port;
  await new Promise(resolve => probe.close(resolve));
  const base = 'http://' + address;
  launch('clarity-server', [], { APP_BIND_ADDRESS: address, PUBLIC_BASE_URL: base,
    APP_ENV: 'development', AUTH_RATE_LIMIT: '200', JOIN_RATE_LIMIT: '200' }).stdout.resume();
  for (let i = 0; i < 100; i++) {
    if (await fetch(base + '/readyz').then(r => r.ok).catch(() => false)) break;
    await delay(50);
  }
  const presenter = launch('clarity', ['present', '--server', base, '--synthetic', '--codec', 'vp8',
    '--viewers', '1', '--no-audio']);
  let rateLimited = 0;
  const invite = await new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(Error('No presenter invitation')), 20000);
    const lines = createInterface({ input: presenter.stdout });
    lines.on('line', line => {
      if (line.includes('signaling message rate limit was exceeded')) rateLimited++;
      const url = line.match(/http:\/\/127\.0\.0\.1:\d+\/r\/\S+/)?.[0];
      if (url) { clearTimeout(timeout); resolve(url); }
    });
    presenter.once('exit', () => { clearTimeout(timeout); reject(Error('Presenter exited')); });
  });
  browser = await chromium.launch({ channel: 'msedge', args: ['--autoplay-policy=no-user-gesture-required'] });
  const page = await browser.newPage();
  await page.addInitScript(instrument);
  await page.goto(invite);
  await page.waitForFunction(() => window.recoveryTrace.frames.length >= 3);
  const initialPeer = await page.evaluate(() => window.recoveryTrace.auth.at(-1).peer);
  const rows = [];
  for (let trial = 1; trial <= 10; trial++) {
    for (const mode of ['signaling', 'new-document']) {
      const mark = await page.evaluate(() => {
        const t = window.recoveryTrace;
        t.sockets.at(-1).socket.close(4000, 'benchmark disconnect');
        return { drop: performance.now(), origin: performance.timeOrigin, authCount: t.auth.length };
      });
      if (mode === 'new-document') {
        await page.goto('about:blank');
        await delay(250);
        await page.goto(invite, { waitUntil: 'commit' });
      }
      const required = mode === 'signaling' ? mark.authCount + 1 : 1;
      await page.waitForFunction(n => {
        const t = window.recoveryTrace;
        return t?.auth.length >= n && t.frames.some(f => f.at >= t.auth.at(-1).at);
      }, required, { timeout: 30000 }).catch(async error => {
        const status = await page.evaluate(() => {
          const t = window.recoveryTrace;
          return { auth: t.auth.map(a => ({ at: a.at, approved: a.approved, resumed: a.resumed })),
            offers: t.offers, frames: t.frames.length, connected: t.connected,
            peers: t.peers.map(p => [p.signalingState, p.iceConnectionState, p.connectionState]) };
        });
        throw new Error('Recovery timed out ' + JSON.stringify({ trial, mode, rateLimited, status }), { cause: error });
      });
      const result = await page.evaluate(async ({ mark, mode, initialPeer }) => {
        const t = window.recoveryTrace;
        const a = t.auth.at(-1);
        const frame = t.frames.find(f => f.at >= a.at);
        const pc = t.peers.findLast(p => p.connectionState === 'connected');
        const stats = await pc?.getStats();
        const video = [...(stats?.values() ?? [])].find(s => s.type === 'inbound-rtp' && s.kind === 'video' && s.framesDecoded > 0);
        if (!a.resumed || !a.approved || a.peer !== initialPeer || !video) throw Error('Session or decoder verification failed');
        return { authMs: a.at - a.start, firstFrameMs: frame.at - a.start, afterAuthMs: frame.at - a.at,
          recoveryMs: performance.timeOrigin - mark.origin + frame.at - mark.drop,
          offersAfterAuthMs: t.offers.filter(at => at >= a.at && at <= frame.at).map(at => at - a.at),
          connectedAfterAuthMs: t.connected.filter(at => at >= a.at && at <= frame.at).map(at => at - a.at),
          framesDuringDisconnect: mode === 'signaling' ? t.frames.filter(f => f.at > mark.drop && f.at < a.at).length : null,
          codec: stats.get(video.codecId)?.mimeType, width: video.frameWidth, height: video.frameHeight };
      }, { mark, mode, initialPeer });
      assert.equal(result.codec, 'video/VP8');
      rows.push({ trial, mode, ...result });
      console.log(JSON.stringify(rows.at(-1)));
      await writeFile('target/windows-first-frame.json', JSON.stringify(rows, null, 2));
      await delay(350);
    }
    // Space trials to avoid consuming the same per-minute signaling quota.
    if (trial < 10) await delay(Number(process.env.CLARITY_TEST_TRIAL_GAP_MS ?? 10000));
  }
  assert.equal(rateLimited, 0, 'presenter signaling rate limit affected the measurements');
} finally {
  try { await browser?.close(); }
  finally {
    for (const child of children.reverse()) {
      if (child.exitCode === null && child.signalCode === null) {
        const closed = once(child, 'exit');
        child.kill();
        await closed;
      }
    }
  }
}
