// Run from web/ with the verified LiveKit binary described in docs/VOICE-LAB.md.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { isIPv4 } from 'node:net';
import { copyFile, mkdir, writeFile, unlink } from 'node:fs/promises';
import { normalize, resolve } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';

// Chromium's brief default beep can fall between SFU activity samples.
// Supply a repeating, voiced harmonic sweep with a short quiet tail.
function microphoneWave(continuous) {
  const rate = 48000;
  const bytes = rate * 2;
  const wave = Buffer.alloc(44 + bytes);
  wave.write('RIFF');
  wave.writeUInt32LE(bytes + 36, 4);
  wave.write('WAVEfmt ', 8);
  wave.writeUInt32LE(16, 16);
  wave.writeUInt16LE(1, 20); // PCM
  wave.writeUInt16LE(1, 22); // mono
  wave.writeUInt32LE(rate, 24);
  wave.writeUInt32LE(bytes, 28);
  wave.writeUInt16LE(2, 32);
  wave.writeUInt16LE(16, 34);
  wave.write('data', 36);
  wave.writeUInt32LE(bytes, 40);
  for (let i = 0; i < rate * (continuous ? 1 : 0.85); i++) {
    const t = i / rate;
    const phase = 2 * Math.PI * (145 * t + 60 * t * t);
    const gain = 0.7 + 0.3 * Math.sin(8 * Math.PI * t);
    wave.writeInt16LE(gain * (12000 * Math.sin(phase) + 7000 * Math.sin(3 * phase)), 44 + 2 * i);
  }
  return wave;
}

const secret = randomBytes(32).toString('hex');
const relay = process.env.CLARITY_VOICE_RELAY;
if (process.env.CLARITY_VOICE_RELEASE !== undefined &&
    (process.env.CLARITY_VOICE_RELEASE !== '1' || process.env.CLARITY_VOICE_NATIVE !== '1' ||
     process.env.CLARITY_TEST_PICKER === '1')) {
  throw new Error('Set CLARITY_VOICE_RELEASE=1 only for the synthetic native voice test');
}
if (process.env.CLARITY_VOICE_SWITCH_STRESS !== undefined &&
    (process.env.CLARITY_VOICE_SWITCH_STRESS !== '1' || process.env.CLARITY_VOICE_NATIVE !== '1')) {
  throw new Error('Set CLARITY_VOICE_SWITCH_STRESS=1 only for the native voice test');
}
if (process.env.CLARITY_VOICE_MOBILE === '1' &&
    (relay || process.env.CLARITY_VOICE_NATIVE === '1' || process.env.CLARITY_VOICE_TEN === '1')) {
  throw new Error('Run the touch check separately from relay, native and ten-profile checks');
}
if (process.env.CLARITY_TEST_PICKER === '1' &&
    (process.platform !== 'win32' || process.env.CLARITY_VOICE_NATIVE !== '1')) {
  throw new Error('The Windows picker check requires CLARITY_VOICE_NATIVE=1 on Windows');
}
if (relay && (!['udp', 'tcp', 'tls'].includes(relay) ||
    process.env.TURN_HOST !== '127.0.0.1' || !process.env.TURN_SHARED_SECRET)) {
  throw new Error('Voice relay tests require an isolated loopback TURN fixture');
}
if (process.env.CLARITY_VOICE_LINK === '1' && (relay || process.env.CLARITY_VOICE_NATIVE === '1' ||
    process.env.CLARITY_VOICE_TEN !== '1' || process.env.CLARITY_VOICE_QUALITY !== '1')) {
  throw new Error('The viewer link requires the isolated ten-profile 1080p test');
}
if (process.env.CLARITY_VOICE_LONG_CAP !== undefined &&
    (process.env.CLARITY_VOICE_LONG_CAP !== '1' || process.env.CLARITY_VOICE_LINK !== '1')) {
  throw new Error('Set CLARITY_VOICE_LONG_CAP=1 only with the constrained viewer');
}
const continuous = process.env.CLARITY_VOICE_GAPS === '1';
if (process.env.CLARITY_VOICE_GAPS !== undefined && (!continuous || process.env.CLARITY_VOICE_LINK !== '1')) {
  throw new Error('Set CLARITY_VOICE_GAPS=1 only with the constrained viewer');
}
const duration = Number(process.env.CLARITY_VOICE_SOAK_SECONDS ?? 0);
if (process.env.CLARITY_VOICE_SOAK_SECONDS !== undefined &&
    (!Number.isInteger(duration) || duration < 30 || duration > 28800 || relay ||
    ['CLARITY_VOICE_MOBILE', 'CLARITY_VOICE_LINK', 'CLARITY_VOICE_NATIVE'].some(key => process.env[key] === '1'))) {
  throw new Error('Use 30 to 28800 seconds with an isolated voice lab');
}
const remoteLab = process.env.CLARITY_VOICE_REMOTE_IP;
if (remoteLab && (!isIPv4(remoteLab) || duration || relay || !process.env.CLARITY_TEST_GROUP_KEY ||
    process.env.CLARITY_VOICE_TEN !== '1' || process.env.CLARITY_VOICE_NATIVE === '1')) {
  throw new Error('A remote quality lab requires a dedicated IPv4, ten browser profiles and a disposable group creator key');
}
if (process.env.CLARITY_SOAK_REMOTE === '1' && (!duration || !process.env.CLARITY_TEST_GROUP_KEY)) {
  throw new Error('Remote runs require a duration and a disposable group creator key');
}
const remote = !!remoteLab || process.env.CLARITY_SOAK_REMOTE === '1';
const restart = process.argv.includes('--restart');
const switchOnly = process.argv.includes('--switch-only');
const resumeOnly = process.argv.includes('--resume-only');
if ((switchOnly || resumeOnly) && (restart || relay || (switchOnly && resumeOnly) ||
    process.env.CLARITY_VOICE_NATIVE !== '1' || process.env.CLARITY_TEST_PICKER === '1')) {
  throw new Error('Use --switch-only or --resume-only separately with the local synthetic native peer');
}
const eviction = process.argv.includes('--eviction-outage');
if (eviction && (restart || process.env.CLARITY_VOICE_NATIVE === '1')) {
  throw new Error('Run eviction outage separately with the local browser lab');
}
if ((restart || eviction) && (remote || duration || relay || process.env.CLARITY_TEST_PICKER === '1' ||
    process.env.CLARITY_VOICE_MOBILE === '1' || process.env.CLARITY_VOICE_TEN === '1')) {
  throw new Error('Run failure checks separately with a local lab');
}
if (remoteLab) {
  const page = await fetch('http://127.0.0.1:3187/onboarding', {
    signal: AbortSignal.timeout(5000), redirect: 'error',
  });
  if (!page.ok || !page.headers.get('content-type')?.startsWith('text/html')) {
    throw new Error('The isolated app must serve the built frontend on forwarded port 3187. HTTP ' + page.status);
  }
  await page.body?.cancel();
}
const port = duration ? 17980 : 17880;
const probe = process.env.CLARITY_VOICE_PROBE;
if (probe !== undefined && (remote || restart || process.env.CLARITY_VOICE_LINK !== '1' ||
    !['media', 'padding', 'padding-50k', 'padding-50k-exact'].includes(probe))) {
  throw new Error('Use media, padding, padding-50k or padding-50k-exact with a local constrained viewer');
}
if (!remote && process.env.CLARITY_VOICE_LINK === '1') console.log('Local viewer probe mode', probe ?? 'media');
const config = {
  port, bind_addresses: ['127.0.0.1'], keys: { localtest: secret },
  video: { dynacast_pause_delay: '100ms' },
  rtc: {
    // Match the optional voice overlay's congestion control.
    congestion_control: {
      use_send_side_bwe: true,
      stream_allocator: probe?.startsWith('padding-50k')
        ? { probe_mode: 'padding', probe_min_bps: 50_000, probe_overage_pct: probe === 'padding-50k' ? 120 : 100 }
        : { probe_mode: probe ?? 'media' },
    },
    ...(process.env.CLARITY_VOICE_LINK === '1' ? { use_ice_lite: true } : {}),
    node_ip: '127.0.0.1', use_external_ip: false, enable_loopback_candidate: true,
    ips: { includes: ['127.0.0.1/32'] }, tcp_port: 0, udp_port: port + 2 },
};
const ready = () => fetch('http://127.0.0.1:' + port + '/', { signal: AbortSignal.timeout(500) })
  .then(r => r.ok).catch(() => false);
if (!remote && await ready()) throw new Error('Voice lab port already in use');
const bin = resolve('../target/voice-lab', process.platform === 'win32' ? 'livekit-server.exe' : 'livekit-server');
await mkdir(resolve('../target/voice-lab'), { recursive: true });
const server = remote || restart ? undefined : spawn(bin, ['--bind', '127.0.0.1'], { windowsHide: true, stdio: 'ignore',
  env: { ...process.env, LIVEKIT_CONFIG: JSON.stringify(config) } });
if (server) await once(server, 'spawn');
const microphone = resolve('../target/voice-lab', 'mic-' + randomBytes(12).toString('hex') + '.wav');
try {
  if (duration) {
    const id = randomBytes(6).toString('hex');
    const name = 'mixed-' + id;
    const ext = process.platform === 'win32' ? '.exe' : '';
    const folder = 'target/voice-lab/' + name;
    await mkdir(resolve('..', folder));
    const binary = folder + '/' + name + ext;
    if (server) await copyFile(resolve('../target/release/clarity-server' + ext), resolve('..', binary));
    Object.assign(process.env, {
      CLARITY_VOICE_TEN: '1', CLARITY_VOICE_QUALITY: '1', CLARITY_SOAK_ID: id,
      ...(server ? { CLARITY_SOAK_SFU_PID: String(server.pid), CLARITY_TEST_SERVER_BINARY: normalize(binary) } : {}),
    });
    console.log('Mixed media lab', name, duration, 'seconds');
  }
  await writeFile(microphone, microphoneWave(continuous), { flag: 'wx' });
  for (let i = 0; server && !(await ready()); i++) {
    if (i >= 60 || server.exitCode !== null) throw new Error('Voice lab did not start');
    await wait(200);
  }
  const direct = 'direct chat needs consent';
  const calls = 'private voice|voice reauthorizes|switching channel|touch viewer|native voice peer';
  const ten = 'ten profiles exchange audio';
  // Each Playwright invocation gets a fresh database. The shared creator
  // can join 16 groups, including those left by retries. Shard within the
  // spec, keeping one worker on the lab ports and DM reloads on a fresh server.
  const shards = 8;
  const groups = Array.from({ length: shards }, (_, index) => [
    '--fully-parallel', '--workers=1', `--shard=${index + 1}/${shards}`,
    '--grep-invert', [ten, calls, direct].join('|'),
  ]);
  const native = process.env.CLARITY_VOICE_NATIVE === '1';
  const loss = (native ? 'native voice peer' : 'private voice') + ' reacts to packet loss';
  const routing = (native ? 'native voice peer routes'
    : 'private voice (routes|carries|shares|closes|plays four)|voice reauthorizes|switching channel') + '|' + loss;
  const watched = 'private voice routes a screen only while watched';
  const splitCalls = (pattern, ...options) => [
    ['--grep', pattern, '--grep-invert', watched, ...options],
    ['--grep', watched, ...options],
  ];
  const runs = process.argv.includes('--packet-loss') ? [['--grep', loss, '--retries=0']] :
    process.argv.includes('--routing') ? (native
      ? [['--grep', routing, '--retries=0']] : splitCalls(routing, '--retries=0')) :
    switchOnly ? [['--grep', 'isolated native channel switches', '--retries=0']] :
    resumeOnly ? [['--grep', 'isolated native screen resume', '--retries=0']] :
    eviction ? [['--grep', 'voice eviction outage']] :
    restart ? [['--grep', 'voice relay process restart']] :
    process.env.CLARITY_VOICE_NATIVE === '1' ? [['--grep', 'native voice peer']] :
    process.env.CLARITY_VOICE_MOBILE === '1' ? [['--grep', 'touch viewer']] :
    relay ? [['--grep', 'private voice forced relay']] : process.env.CLARITY_VOICE_TEN === '1' ? [['--grep', ten]] :
      [...groups, ['--grep', direct], ...splitCalls(calls), ['--grep', ten]];
  for (const selection of runs) {
    const suite = spawn(process.execPath, ['node_modules/@playwright/test/cli.js', 'test', 'groups.spec.ts', '--reporter=list', ...selection], {
      windowsHide: true, stdio: 'inherit', env: { ...process.env, CLARITY_TEST_VOICE: '1', CLARITY_TEST_WAVE: microphone,
        // Ten profiles negotiate 90 microphone links on one machine. Use the
        // production React runtime for this load. Vite keeps --mode test.
        ...(selection.includes(ten) && !remote && !duration && { NODE_ENV: 'production' }),
        CLARITY_TEST_SWITCH_ONLY: switchOnly ? '1' : '',
        CLARITY_TEST_RESUME_ONLY: resumeOnly ? '1' : '',
        ...(process.argv.includes('--routing') && !remote ? { METRICS_BIND_ADDRESS: '127.0.0.1:3189' } : {}),
        CLARITY_RESTART_CONFIG: restart ? JSON.stringify(config) : '',
        CLARITY_EVICTION_OUTAGE: eviction ? '1' : '0',
        CLARITY_TEST_GROUPS: '1', CLARITY_LAB_SECRET: secret, CLARITY_TEST_SERVER_PORT: duration && !remote ? '3190' : '3187',
        CLARITY_TEST_WEB_PORT: '5317', TURN_CREDENTIAL_TTL_SECONDS: relay || process.env.CLARITY_VOICE_NATIVE === '1' ? '20' : '3600' },
    });
    const [code] = await once(suite, 'exit');
    if (code !== 0) {
      process.exitCode = code ?? 1;
      break;
    }
  }
} finally {
  if (server && server.exitCode === null && server.signalCode === null) {
    const exited = once(server, 'exit');
    server.kill();
    await exited;
  }
  await unlink(microphone).catch(() => {});
}
