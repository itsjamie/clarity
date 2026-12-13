// Usage: node scripts/windows-package-smoke.mjs <unpacked MSIX directory> <clarity-server.exe> [--audio]
import { spawn } from 'node:child_process';
import { resolve, join } from 'node:path';
import { createServer } from 'node:net';
import { copyFile, mkdir, mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { setTimeout as delay } from 'node:timers/promises';
import { once } from 'node:events';

const [directory, serverPath] = process.argv.slice(2);
if (!directory || !serverPath) throw new Error('Supply the unpacked MSIX directory and server executable.');
const portProbe = createServer();
portProbe.listen(0, '127.0.0.1');
await once(portProbe, 'listening');
const port = portProbe.address().port;
await new Promise(done => portProbe.close(done));
const address = '127.0.0.1:' + port;
const url = 'http://' + address;
const server = spawn(resolve(serverPath), { windowsHide: true, stdio: 'ignore',
  env: { ...process.env, APP_BIND_ADDRESS: address, PUBLIC_BASE_URL: url, APP_ENV: 'development' } });
const scratch = await mkdtemp(join(tmpdir(), 'clarity-package-'));
let presenter;
try {
  let ready = false;
  for (let i = 0; i < 50 && !ready; i++) {
    ready = await fetch(url).then(response => response.ok).catch(() => false);
    if (!ready) await delay(100);
  }
  if (!ready) throw new Error('Local Clarity server failed to serve the web app.');
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(GST|PKG_CONFIG|PATH$)/i.test(name)));
  env.PATH = join(process.env.SystemRoot, 'System32');
  env.CLARITY_CONFIG_DIR = scratch;
  env.GST_REGISTRY = join(scratch, 'registry.bin');
  env.GST_DEBUG = 'GST_PLUGIN_LOADING:3';
  env.GST_DEBUG_FILE = join(scratch, 'plugin-loading-%p.log');
  if (process.argv.includes('--media-foundation')) {
    const bundled = join(resolve(directory), 'lib', 'gstreamer-1.0');
    const plugins = join(scratch, 'plugins');
    await mkdir(plugins);
    for (const name of await readdir(bundled)) {
      if (!name.toLowerCase().includes('nvcodec') && name.endsWith('.dll')) {
        await copyFile(join(bundled, name), join(plugins, name));
      }
    }
    env.GST_PLUGIN_SYSTEM_PATH_1_0 = plugins;
    // Windows loads plugin dependencies by name, including those used by the scanner.
    env.PATH = join(resolve(directory), 'bin') + ';' + env.PATH;
  }
  presenter = spawn(join(resolve(directory), 'bin', 'clarity.exe'), [
    'present', '--server', url, '--synthetic', ...(process.argv.includes('--audio') ? [] : ['--no-audio']), '--width', '2560', '--height', '1440',
    '--codec', 'h264', '--viewers', '4',
  ], { env, windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] });
  const invitation = await new Promise((accept, reject) => {
    const timeout = setTimeout(() => reject(new Error('No invitation from packaged presenter.')), 15000);
    let output = '';
    presenter.stdout.on('data', chunk => {
      output += chunk.toString();
      const match = output.match(/(http:\/\/127\.0\.0\.1:\d+\/r\/[^\s]+)\s/);
      if (match) { clearTimeout(timeout); accept(match[1]); output = ''; }
    });
    presenter.once('exit', code => { clearTimeout(timeout); reject(new Error('Presenter exited with ' + code)); });
    presenter.once('error', error => { clearTimeout(timeout); reject(error); });
  });
  process.env.CLARITY_TEST_INVITE = invitation;
  process.env.CLARITY_TEST_PRESENTER_PID = String(presenter.pid);
  await import('./windows-viewers.mjs');
  // A missing scanner DLL can still yield a working presenter via in-process fallback.
  for (const file of await readdir(scratch)) {
    if (!file.startsWith('plugin-loading-')) continue;
    const trace = await readFile(join(scratch, file), 'utf8');
    const failure = trace.split(/\r?\n/).find(line => /Unexpected child process exit state|Failed to load plugin/i.test(line));
    if (failure) throw new Error('The packaged GStreamer plugin scan failed: ' + failure);
  }
} finally {
  const stopped = [presenter, server].filter(child => child?.pid && child.exitCode === null && child.signalCode === null)
    .map(child => { const closed = once(child, 'close'); child.kill(); return closed; });
  await Promise.all(stopped);
  await rm(scratch, { recursive: true, force: true, maxRetries: 4 });
}
