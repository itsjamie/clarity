// From the repository root on Windows: cargo build --release -p clarity-server
// Then run: node web/scripts/windows-server-load.mjs (Node 22+).
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

async function withServer(run) {
  const listener = net.createServer();
  listener.listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const address = '127.0.0.1:' + listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  const base = 'http://' + address;
  const child = spawn(path.resolve('target/release/clarity-server.exe'), [], {
    windowsHide: true, stdio: 'ignore', env: {
      ...process.env, APP_ENV: 'development', LOG_LEVEL: 'off', APP_BIND_ADDRESS: address,
      PUBLIC_BASE_URL: base, ALLOWED_ORIGINS: base, ROOM_CREATION_RATE_LIMIT: '50000',
      JOIN_RATE_LIMIT: '50000', AUTH_RATE_LIMIT: '50000',
    },
  });
  const exit = once(child, 'exit');
  try {
    for (let i = 0; i < 100; i++) {
      if (await fetch(base + '/readyz').then(r => r.ok).catch(() => false)) {
        return await run(base, child.pid);
      }
      await delay(50);
    }
    throw Error('Server did not become ready');
  } finally {
    child.kill();
    await exit;
  }
}

async function room(base) {
  const r = await fetch(base + '/api/v1/rooms', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ maximumViewers: 10, accessPolicy: 'public' }),
  });
  assert.equal(r.status, 201, 'room creation');
  return r.json();
}

function authenticate(base, message) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(base.replace('http:', 'ws:') + '/api/v1/ws', {
      headers: { origin: base },
    });
    const timeout = setTimeout(() => { reject(Error('auth timeout')); ws.close(); }, 15000);
    const send = data => ws.send(JSON.stringify({ protocolVersion: message.protocolVersion, ...data }));
    ws.onopen = () => send(message);
    ws.onerror = () => { clearTimeout(timeout); reject(Error('socket error')); };
    ws.onclose = () => { clearTimeout(timeout); reject(Error('socket closed')); };
    ws.onmessage = ({ data }) => {
      const reply = JSON.parse(data);
      if (reply.type === 'heartbeat:ping') send({ type: 'heartbeat:pong', nonce: reply.nonce });
      if (reply.type === 'auth:succeeded') {
        clearTimeout(timeout);
        resolve({ ws, reply });
      } else if (reply.type === 'error' || reply.type === 'auth:failed') {
        clearTimeout(timeout);
        reject(Error(reply.code));
        ws.close();
      }
    };
  });
}

function checkSeat(reply, roomId, peerId) {
  assert.equal(reply.roomId, roomId);
  assert.equal(reply.role, 'viewer');
  assert.equal(reply.peerId, peerId);
  assert(reply.snapshot.approvedViewers.some(p =>
    p.peerId === peerId && p.connected && p.viewerState === 'approved'), 'missing approved seat');
}

async function burst(base, users) {
  const viewers = [];
  const presenters = [];
  for (let i = 0; i < users / 10; i++) {
    const r = await room(base);
    const common = { protocolVersion: r.protocolVersion, roomId: r.roomId };
    const presenter = await authenticate(base, { ...common, type: 'auth:presenter',
      requestId: 'present', presenterSecret: r.presenterSecret });
    presenters.push(presenter.ws);
    const group = await Promise.all(Array.from({ length: 10 }, async (_, j) => {
      const { ws, reply } = await authenticate(base, { ...common, type: 'auth:viewer',
        viewerSecret: new URL(r.viewerUrl).hash.slice(1), displayName: 'Viewer ' + j, requestId: 'join' });
      checkSeat(reply, r.roomId, reply.peerId);
      return { ws, common, peerId: reply.peerId, resumeToken: reply.resumeToken };
    }));
    viewers.push(...group);
  }
  await Promise.all(viewers.map(({ ws }) => {
    const closed = once(ws, 'close');
    ws.close();
    return closed;
  }));
  await delay(250);
  const start = performance.now();
  const resumed = [];
  const failures = {};
  const times = await Promise.all(viewers.map(async v => {
    try {
      const { ws, reply } = await authenticate(base, { ...v.common, type: 'session:resume',
        requestId: 'resume', resumeToken: v.resumeToken });
      resumed.push(ws);
      checkSeat(reply, v.common.roomId, v.peerId);
      return performance.now() - start;
    } catch (err) {
      failures[err.message] = (failures[err.message] ?? 0) + 1;
      return null;
    }
  }));
  const ok = times.filter(t => t !== null).sort((a,b) => a-b);
  const percentile = p => ok[Math.ceil(ok.length * p) - 1] ?? null;
  for (const ws of [...resumed, ...presenters]) ws.close();
  return { users, rooms: users / 10, verified: ok.length, failures, p95Ms: percentile(.95), p99Ms: percentile(.99), lastMs: ok.at(-1) };
}

async function idle(base, pid) {
  const rows = [];
  let current = 0;
  for (const rooms of [0, 1000, 10000]) {
    while (current < rooms) {
      const count = Math.min(20, rooms - current);
      await Promise.all(Array.from({ length: count }, () => room(base)));
      current += count;
    }
    await delay(1500);
    const script = `$p=Get-Process -Id ${pid}
      $rows=foreach ($i in 1..3) {
        $p.Refresh()
        $cpu=$p.TotalProcessorTime.TotalSeconds
        $watch=[Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds 10
        $p.Refresh()
        [pscustomobject]@{seconds=$watch.Elapsed.TotalSeconds;cpuSeconds=$p.TotalProcessorTime.TotalSeconds-$cpu}
      }
      $rows | ConvertTo-Json -Compress`;
    const samples = JSON.parse(execFileSync('powershell.exe',['-NoProfile','-Command',script],{windowsHide:true,encoding:'utf8'}));
    const cpu = samples.reduce((s,v)=>s+v.cpuSeconds,0);
    const wall = samples.reduce((s,v)=>s+v.seconds,0);
    const row = { rooms, samples, percentOfOneCore: 100 * cpu / wall };
    rows.push(row);
    console.log(JSON.stringify(row));
  }
  return rows;
}

const results = { bursts: [], idle: [] };
const output = 'target/windows-server-load.json';
for (const users of [100, 500, 2000]) {
  for (let trial = 1; trial <= 3; trial++) {
    const row = await withServer(base => burst(base, users));
    results.bursts.push({ trial, ...row });
    console.log(JSON.stringify(row));
    await writeFile(output, JSON.stringify(results, null, 2));
  }
}
results.idle = await withServer(idle);
await writeFile(output, JSON.stringify(results, null, 2));
if (results.bursts.some(row => row.verified !== row.users)) process.exitCode = 1;
