// Run from web/ with the verified LiveKit binary described in docs/VOICE-LAB.md.
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { resolve } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';

const secret = randomBytes(32).toString('hex');
const relay = process.env.CLARITY_VOICE_RELAY;
if (relay && (!['udp', 'tcp', 'tls'].includes(relay) ||
    process.env.TURN_HOST !== '127.0.0.1' || !process.env.TURN_SHARED_SECRET)) {
  throw new Error('Voice relay tests require an isolated loopback TURN fixture');
}
const config = {
  port: 17880, bind_addresses: ['127.0.0.1'], keys: { localtest: secret },
  rtc: { node_ip: '127.0.0.1', use_external_ip: false, enable_loopback_candidate: true,
    ips: { includes: ['127.0.0.1/32'] }, tcp_port: 0, udp_port: 17882 },
};
const ready = () => fetch('http://127.0.0.1:17880/', { signal: AbortSignal.timeout(500) })
  .then(r => r.ok).catch(() => false);
if (await ready()) throw new Error('Voice lab port already in use');
const bin = resolve('../target/voice-lab', process.platform === 'win32' ? 'livekit-server.exe' : 'livekit-server');
const server = spawn(bin, ['--bind', '127.0.0.1'], { windowsHide: true, stdio: 'ignore',
  env: { ...process.env, LIVEKIT_CONFIG: JSON.stringify(config) } });
await once(server, 'spawn');
try {
  for (let i = 0; !(await ready()); i++) {
    if (i >= 60 || server.exitCode !== null) throw new Error('Voice lab did not start');
    await wait(200);
  }
  const selection = relay ? ['--grep', 'private voice forced relay'] :
    process.env.CLARITY_VOICE_NATIVE === '1' ? ['--grep', 'native voice peer'] : [];
  const suite = spawn(process.execPath, ['node_modules/@playwright/test/cli.js', 'test', 'groups.spec.ts', '--reporter=list', ...selection], {
    windowsHide: true, stdio: 'inherit', env: { ...process.env, CLARITY_TEST_VOICE: '1',
      CLARITY_TEST_GROUPS: '1', CLARITY_LAB_SECRET: secret, CLARITY_TEST_SERVER_PORT: '3187',
      CLARITY_TEST_WEB_PORT: '5317', TURN_CREDENTIAL_TTL_SECONDS: relay || process.env.CLARITY_VOICE_NATIVE === '1' ? '20' : '3600' },
  });
  const [code] = await once(suite, 'exit');
  process.exitCode = code ?? 1;
} finally {
  if (server.exitCode === null && server.signalCode === null) {
    const exited = once(server, 'exit');
    server.kill();
    await exited;
  }
}
