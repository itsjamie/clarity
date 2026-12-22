// Opt-in release CLI check. The dedicated TURN fixture must only serve UDP.
// See docs/RELAY.md. Never print child logs, invitations or credentials.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer, isIPv4 } from 'node:net';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const { CLARITY_UDP_LAB, TURN_HOST, TURN_PORT, TURNS_PORT, TURN_SHARED_SECRET } = process.env;
const port = value => /^[1-9]\d{0,4}$/.test(value) && Number(value) <= 65535;
if (CLARITY_UDP_LAB !== '1' || !isIPv4(TURN_HOST) || !port(TURN_PORT) ||
    !port(TURNS_PORT) || !TURN_SHARED_SECRET || TURN_SHARED_SECRET.length < 32) {
  throw Error('Set the isolated UDP lab environment described in docs/RELAY.md');
}
const env = { ...process.env, CLARITY_MEDIA_HEADLESS: '1', RUST_LOG: 'info' };
delete env.TURN_SHARED_SECRET;
delete env.GST_DEBUG_FILE;
const processes = [];
function start(name, args, settings, consume) {
  const suffix = process.platform === 'win32' ? '.exe' : '';
  const binary = fileURLToPath(new URL('../target/release/' + name + suffix, import.meta.url));
  const child = spawn(binary, args, { windowsHide: true, env: settings });
  processes.push(child);
  child.on('error', () => { child.failed = true; });
  for (const input of [child.stdout, child.stderr]) {
    createInterface({ input }).on('line', consume);
  }
}

function running() {
  if (processes.some(p => p.failed || p.exitCode !== null || p.signalCode !== null)) {
    throw Error('A release binary stopped unexpectedly');
  }
}

async function until(description, check) {
  const deadline = performance.now() + 25_000;
  do {
    running();
    if (await check()) return;
    await delay(200);
  } while (performance.now() < deadline);
  throw Error('Timed out waiting for ' + description);
}

const probe = createServer();
await once(probe.listen(0, '127.0.0.1'), 'listening');
const bind = '127.0.0.1:' + probe.address().port;
const origin = 'http://' + bind;
const closed = once(probe, 'close');
probe.close();
await closed;

try {
  start('clarity-server', [], {
    ...env, APP_ENV: 'development', APP_BIND_ADDRESS: bind,
    PUBLIC_BASE_URL: origin, ALLOWED_ORIGINS: origin,
    GROUPS_DB_PATH: '', GROUPS_CREATOR_KEY: '', METRICS_BIND_ADDRESS: '',
    // Advertise TLS alongside ordinary TCP and UDP. No TLS listener exists.
    TURN_TLS_CERT_PATH: 'unused', TURN_TLS_KEY_PATH: 'unused', TURN_SHARED_SECRET,
  }, () => {});
  await until('local server', () => fetch(origin + '/readyz', { signal: AbortSignal.timeout(500) })
    .then(response => response.ok).catch(() => false));
  let invitation;
  start('clarity', ['present', '--server', origin, '--synthetic', '--codec', 'vp8',
    '--width', '640', '--height', '360', '--force-relay'], env, line => {
    if (line.trim().startsWith(origin + '/r/')) invitation = line.trim();
  });
  await until('synthetic room', () => invitation);
  let frames = 0;
  const rates = [];
  start('clarity', ['view', invitation, '--force-relay'], {
    ...env, GST_DEBUG: 'videodecoder:6', GST_DEBUG_NO_COLOR: '1',
  }, line => {
    if (/gst_video_decoder_finish_frame:<[^>]+> finish frame /u.test(line)) frames++;
    const stats = /640x360 VP8 (\d+) kbps/u.exec(line);
    if (stats && Number(stats[1]) > 0) rates.push(Number(stats[1]));
  });
  await until('decoded VP8 video with measurable bitrate', () => frames > 0 && rates.length > 0);
  for (let sample = 0; sample < 5; sample++) {
    const before = frames;
    await delay(3000);
    running();
    if (frames - before < 5) throw Error('Native video stopped advancing');
    console.log('Decoded frames in three seconds', frames - before);
  }
  if (rates.length < 4) throw Error('Missing sustained bitrate reports');
  console.log('Release CLI relay passed, VP8 kbps range', Math.min(...rates), Math.max(...rates));
} finally {
  for (const p of processes.reverse()) {
    if (!p.pid || p.exitCode !== null || p.signalCode !== null) continue;
    const exited = once(p, 'exit');
    p.kill();
    await exited;
  }
}
