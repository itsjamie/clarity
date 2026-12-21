// Disposable voice experiment. Loopback unless explicitly run with --ssh-lab.
// See docs/VOICE-LAB.md for prerequisites. Never uses a microphone.
import { chromium } from '@playwright/test';
import { spawn, execFileSync } from 'node:child_process';
import { createHmac, randomBytes } from 'node:crypto';
import { resolve } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

const staging = process.argv.includes('--ssh-lab');
const redundancy = process.argv.includes('--red');
async function remoteServer() {
  const [alias, ip, mediaPort] = ['VOICE_LAB_HOST', 'VOICE_LAB_IP', 'VOICE_LAB_PORT'].map(k => process.env[k]);
  if (!/^[A-Za-z0-9][A-Za-z0-9.-]*$/.test(alias ?? '') || !ip || !mediaPort) {
    throw new Error('Set VOICE_LAB_HOST, VOICE_LAB_IP and VOICE_LAB_PORT');
  }
  const program = readFileSync('../scripts/voice-lab.py').toString('base64');
  const ssh = spawn('ssh', ['-T', '-o', 'BatchMode=yes', '-o', 'ExitOnForwardFailure=yes', '-o', 'ConnectTimeout=8',
    '-L', '127.0.0.1:17880:127.0.0.1:17880', alias,
    'systemd-run --user --quiet --pipe --wait --collect -p RuntimeMaxSec=180 -p MemoryMax=512M -p CPUQuota=100% ' +
    'python3 -u -c "import base64;exec(base64.b64decode(\'' + program + '\'))"'],
    { windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] });
  const lines = createInterface({ input: ssh.stdout })[Symbol.asyncIterator]();
  ssh.stdin.on('error', () => ssh.kill());
  ssh.stdin.write(JSON.stringify({ secret, ip, port: Number(mediaPort) }) + '\n');
  if ((await lines.next()).value !== 'ready') throw new Error('SSH lab failed to start');
  ssh.sample = async () => {
    ssh.stdin.write('sample\n');
    const { value } = await lines.next();
    if (!value) throw new Error('Missing SFU measurement');
    return JSON.parse(value);
  };
  ssh.cleanup = async () => {
    ssh.stdin.end('stop\n');
    if ((await lines.next()).value !== 'clean') throw new Error('Check remote cleanup');
  };
  return ssh;
}

const lab = resolve('../target/voice-lab');
const people = 10;
const secret = randomBytes(32).toString('hex');
const key = 'localtest';
const port = 17880;
const url = 'ws://127.0.0.1:' + port;
const config = {
  port, bind_addresses: ['127.0.0.1'], keys: { [key]: secret },
  rtc: { node_ip: '127.0.0.1', use_external_ip: false, enable_loopback_candidate: true,
    ips: { includes: ['127.0.0.1/32'] }, tcp_port: 0, udp_port: 17882 },
};
function token(i) {
  const encode = value => Buffer.from(JSON.stringify(value)).toString('base64url');
  const header = encode({ alg: 'HS256', typ: 'JWT' });
  const body = encode({ iss: key, sub: 'listener-' + i, exp: Math.floor(Date.now()/1000) + 180,
    video: { roomJoin: true, room: 'lab', canPublish: true, canSubscribe: true, canPublishData: false } });
  const value = header + '.' + body;
  return value + '.' + createHmac('sha256', secret).update(value).digest('base64url');
}

async function setup({ mode, count, url, tokens, red }) {
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const peers = new Set();
  const Native = window.RTCPeerConnection;
  window.RTCPeerConnection = class extends Native {
    constructor(...args) { super(...args); peers.add(this); }
  };
  const context = new AudioContext({ sampleRate: 48000 });
  await context.resume();
  const silent = context.createGain();
  silent.gain.value = 0;
  silent.connect(context.destination);
  const receivers = new Map();
  const sources = Array.from({ length: count }, (_, i) => {
    const oscillator = context.createOscillator();
    oscillator.frequency.value = 300 + i * 65;
    const gain = context.createGain();
    gain.gain.value = 0.08;
    const dest = context.createMediaStreamDestination();
    dest.channelCount = 1;
    oscillator.connect(gain).connect(dest);
    oscillator.start();
    return { gain, track: dest.stream.getAudioTracks()[0] };
  });
  function listen(i, j, track) {
    const analyser = context.createAnalyser();
    analyser.fftSize = 512;
    // Chromium starts its WebRTC playout engine on media-element attachment.
    // The analyser reads the same stream through a silent Web Audio graph.
    const stream = new MediaStream([track]);
    const player = new Audio();
    player.srcObject = stream;
    player.muted = true;
    void player.play();
    const source = context.createMediaStreamSource(stream);
    source.connect(analyser).connect(silent);
    receivers.set(i + '/' + j, { analyser, source, track, player });
  }
  const links = [];
  async function mesh(i, j) {
    const a = new RTCPeerConnection({ iceServers: [] });
    const b = new RTCPeerConnection({ iceServers: [] });
    links.push({ i, j, a, b });
    for (const [local, remote, x, y] of [[a,b,i,j], [b,a,j,i]]) {
      local.addTrack(sources[x].track);
      local.ontrack = e => listen(x, y, e.track);
      local.onicecandidate = e => {
        if (!e.candidate) return;
        if (remote.remoteDescription) void remote.addIceCandidate(e.candidate);
        else remote.addEventListener('signalingstatechange', () => {
          if (remote.remoteDescription) void remote.addIceCandidate(e.candidate);
        }, { once: true });
      };
    }
    await a.setLocalDescription(await a.createOffer());
    await b.setRemoteDescription(a.localDescription);
    await b.setLocalDescription(await b.createAnswer());
    await a.setRemoteDescription(b.localDescription);
  }
  const rooms = [];
  async function join(i) {
    const { Room, RoomEvent, Track } = window.LivekitClient;
    const room = new Room({ adaptiveStream: false, dynacast: false, disconnectOnPageLeave: false });
    rooms[i] = room;
    room.on(RoomEvent.TrackSubscribed, (track, _publication, peer) =>
      listen(i, Number(peer.identity.split('-')[1]), track.mediaStreamTrack));
    await room.connect(url, tokens[i], { autoSubscribe: true });
    await room.localParticipant.publishTrack(sources[i].track.clone(), {
      source: Track.Source.Microphone, dtx: red, red, forceStereo: false, audioPreset: { maxBitrate: 32000 },
    });
  }
  const ids = sources.map((_, i) => i);
  const buf = new Float32Array(512);
  function peak(receiver) {
    receiver.analyser.getFloatTimeDomainData(buf);
    let max = 0;
    for (const v of buf) max = Math.max(Math.abs(v), max);
    return max;
  }
  async function flowing(expected) {
    const until = performance.now() + 20000;
    let heard;
    do {
      await sleep(100);
      heard = [...receivers.values()].filter(r => r.track.readyState === 'live' && peak(r) > 0.005).length;
      if (heard === expected) return;
    } while (performance.now() < until);
    const pc = [...peers][0];
    const stats = [...(await pc.getStats()).values()].filter(r => ['outbound-rtp','inbound-rtp'].includes(r.type))
      .map(r => ({ sent: r.bytesSent, received: r.bytesReceived, samples: r.totalSamplesReceived, energy: r.totalAudioEnergy }));
    throw new Error('Expected ' + expected + ' audible tracks, heard ' + heard + ' of ' + receivers.size +
      ' ' + JSON.stringify({ state: context.state, first: pc.connectionState, stats }));
  }
  const start = performance.now();
  if (mode === 'mesh') {
    for (const i of ids) await Promise.all(ids.slice(0,i).map(j => mesh(i,j)));
  } else await Promise.all(ids.map(join));
  await flowing(count * (count - 1));
  const setupMs = Math.round(performance.now() - start);
  // Apply the same browser RTP cap after SDK defaults and negotiation.
  for (const pc of peers) {
    for (const sender of pc.getSenders()) {
      if (sender.track?.kind !== 'audio') continue;
      if (red && ![pc.localDescription, pc.remoteDescription].every(description =>
        /a=rtpmap:\d+ red\/48000/i.test(description?.sdp ?? ''))) {
        throw new Error('Redundant audio missing from sender negotiation');
      }
      const params = sender.getParameters();
      for (const encoding of params.encodings) encoding.maxBitrate = 32000;
      await sender.setParameters(params);
      if (sender.getParameters().encodings.some(e => e.maxBitrate !== 32000)) {
        throw new Error('Audio cap not applied');
      }
    }
  }
  window.sample = async () => {
    const totals = { sent: 0, received: 0, transmitted: 0, incoming: 0, lost: 0, packets: 0, jitter: 0, relays: 0, wireUp: 0, wireDown: 0 };
    const codecs = new Set();
    for (const pc of peers) {
      if (pc.connectionState !== 'connected') continue;
      const report = await pc.getStats();
      report.forEach(s => {
        if (s.type === 'outbound-rtp' && s.kind === 'audio') {
          codecs.add(report.get(s.codecId)?.mimeType);
          totals.sent += s.bytesSent;
          totals.transmitted++;
        }
        if (s.type === 'inbound-rtp' && s.kind === 'audio') {
          totals.received += s.bytesReceived;
          totals.lost += s.packetsLost;
          totals.packets += s.packetsReceived;
          totals.jitter += s.jitter;
          totals.incoming++;
        }
        if (s.type === 'transport' && s.selectedCandidatePairId) {
          const pair = report.get(s.selectedCandidatePairId);
          totals.wireUp += pair.bytesSent;
          totals.wireDown += pair.bytesReceived;
          if ([pair.localCandidateId, pair.remoteCandidateId].some(id => report.get(id)?.candidateType === 'relay')) totals.relays++;
        }
      });
    }
    return { ...totals, codecs: [...codecs], at: performance.now() };
  };
  window.probe = async () => {
    // Time a rising edge between audio graphs, excluding hardware I/O.
    const delays = [];
    const receiver = receivers.get('1/0');
    for (let repeat = 0; repeat < 5; repeat++) {
      sources[0].gain.gain.value = 0;
      await sleep(450);
      if (peak(receiver) > 0.02) throw new Error('Pulse baseline not quiet');
      const began = performance.now();
      sources[0].gain.gain.value = 0.08;
      while (peak(receiver) < 0.025) {
        if (performance.now() - began > 2000) throw new Error('Pulse lost');
        await sleep(4);
      }
      delays.push(Math.round(performance.now() - began));
      await sleep(200);
    }
    if (mode === 'mesh') {
      for (const link of links) if (!link.i || !link.j) { link.a.close(); link.b.close(); }
    } else await rooms[0].disconnect();
    for (const [id, receiver] of receivers) {
      if (id.startsWith('0/') || id.endsWith('/0')) {
        receiver.source.disconnect();
        receiver.player.srcObject = null;
        receivers.delete(id);
      }
    }
    await flowing((count - 1) * (count - 2));
    const began = performance.now();
    if (mode === 'mesh') await Promise.all(ids.slice(1).map(i => mesh(i,0)));
    else await join(0);
    await flowing(count * (count - 1));
    return { pulseMs: delays, rejoinMs: Math.round(performance.now() - began) };
  };
  return setupMs;
}

async function measure(mode, server) {
  const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required', '--mute-audio'] });
  const deadline = setTimeout(() => void browser.close(), 90000);
  try {
    const cdp = await browser.newBrowserCDPSession();
    const cpu = async () => (await cdp.send('SystemInfo.getProcessInfo')).processInfo.reduce((sum, p) => sum + p.cpuTime, 0);
    const serverCPU = () => server && process.platform === 'win32' ? Number(execFileSync('powershell.exe',
      ['-NoProfile', '-Command', '(Get-Process -Id ' + server.pid + ').CPU.ToString([cultureinfo]::InvariantCulture)'],
      { windowsHide: true, encoding: 'utf8' })) : 0;
    const page = await browser.newPage();
    if (server) await page.goto('http://127.0.0.1:' + port + '/');
    else {
      const origin = 'http://127.0.0.1:' + port + '/lab';
      await page.route(origin, route => route.fulfill({ contentType: 'text/html', body: '<title>Voice lab</title>' }));
      await page.goto(origin);
    }
    if (server) await page.addScriptTag({ path: resolve(lab, 'package/dist/livekit-client.umd.js') });
    const red = Boolean(server && redundancy);
    const setupMs = await page.evaluate(setup, { mode, count: people, url, red, tokens: Array.from({ length: people }, (_, i) => token(i)) });
    await wait(1500);
    const initialCPU = server?.sample ? await server.sample() : serverCPU();
    const cpuStart = performance.now();
    const browserCPU = await cpu();
    const a = await page.evaluate(() => window.sample());
    await wait(10000);
    const b = await page.evaluate(() => window.sample());
    const seconds = (b.at - a.at) / 1000;
    const chromiumCores = ((await cpu()) - browserCPU) / seconds;
    const end = server?.sample ? await server.sample() : null;
    const sfuCores = end ? (end.cpu - initialCPU.cpu) / (end.at - initialCPU.at) : !server ? 0 : process.platform === 'win32'
      ? (serverCPU() - initialCPU) * 1000 / (performance.now() - cpuStart) : null;
    for (const s of [a, b]) {
      if (s.incoming !== 90 || s.transmitted !== (server ? 10 : 90) || s.relays ||
          s.codecs.length !== 1 || s.codecs[0]?.toLowerCase() !== 'audio/opus') {
        throw new Error('Unexpected streams ' + JSON.stringify(s));
      }
    }
    for (const counter of ['sent', 'received', 'packets', 'wireUp', 'wireDown']) {
      if (!(b[counter] > a[counter])) throw new Error('Invalid counter: ' + counter);
    }
    const kbpsPerSender = (b.sent - a.sent) * 8 / seconds / 1000 / b.transmitted;
    if (red ? kbpsPerSender < 58 || kbpsPerSender > 76 : Math.abs(kbpsPerSender - 32) > 3.2) {
      throw new Error('Unexpected sender bitrate ' + kbpsPerSender);
    }
    const probe = await page.evaluate(() => window.probe());
    console.log(JSON.stringify({ mode, people, red, codecs: b.codecs, browser: browser.version(), setupMs, seconds,
      kbpsPerSender, audioUpKbpsPerPerson: (b.sent-a.sent)*8/seconds/1000/people,
      audioDownKbpsPerPerson: (b.received-a.received)*8/seconds/1000/people,
      iceUpKbpsPerPerson: (b.wireUp-a.wireUp)*8/seconds/1000/people,
      iceDownKbpsPerPerson: (b.wireDown-a.wireDown)*8/seconds/1000/people,
      chromiumCores, sfuCores, ...(end && { peakKiB: end.peakKiB,
        hostTxKbps: (end.hostTx - initialCPU.hostTx) * 8 / (end.at - initialCPU.at) / 1000 }),
      tracksSent: b.transmitted, tracksReceived: b.incoming,
      packetsReceived: b.packets-a.packets, packetsLost: b.lost-a.lost,
      meanJitterMs: 1000*b.jitter/b.incoming, relayed: b.relays, ...probe }));
  } finally { clearTimeout(deadline); await browser.close(); }
}

if (!process.argv.includes('--sfu-only')) await measure('mesh');
if (!process.argv.includes('--mesh-only')) {
  const server = staging ? await remoteServer() : spawn(resolve(lab, process.platform === 'win32' ? 'livekit-server.exe' : 'livekit-server'),
    ['--bind', '127.0.0.1'], { windowsHide: true, env: { ...process.env, LIVEKIT_CONFIG: JSON.stringify(config) },
      stdio: 'ignore' });
  const close = () => server.kill();
  process.once('SIGINT', close);
  process.once('SIGTERM', close);
  try {
    const attempts = staging ? 260 : 50;
    for (let n = 0; n < attempts; n++) {
      await wait(200);
      if (server.exitCode !== null) throw new Error('Loopback SFU failed to start');
      const ready = await fetch('http://127.0.0.1:' + port + '/', { signal: AbortSignal.timeout(1000) }).catch(() => null);
      if (ready?.ok) break;
      if (n === attempts - 1) throw new Error('SFU readiness timeout');
    }
    await measure('sfu', server);
  } finally {
    process.off('SIGINT', close);
    process.off('SIGTERM', close);
    if (server.exitCode === null && server.signalCode === null) {
      const exited = once(server, 'exit');
      if (server.cleanup) await server.cleanup();
      else close();
      await exited;
    }
  }
}
