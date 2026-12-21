// Opt-in stable executable paths for native network tests. This command
// never edits the firewall and never changes Cargo's original artifacts.
import { constants, copyFileSync, unlinkSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(import.meta.url);
const root = dirname(dirname(script));
const suites = new Set([
  'clarity_media', 'audio_exclusion', 'codec_fallback', 'loopback',
  'native_turn', 'negotiation', 'presence', 'presenter', 'voice_echo', 'windows_capture',
]);

function run(exe, args) {
  const child = spawnSync(exe, args, { stdio: 'inherit' });
  if (child.error) throw child.error;
  return child.status ?? 1;
}

function runTest(binary, args) {
  const original = resolve(binary);
  const name = /^([a-z_]+)-[0-9a-f]{16}\.exe$/i.exec(basename(original))?.[1];
  const dir = dirname(original);
  if (!suites.has(name) || basename(dir) !== 'deps' ||
      dirname(dirname(dir)).toLowerCase() !== join(root, 'target').toLowerCase()) {
    return run(original, args);
  }
  const stable = join(dir, 'clarity-test-' + name + '.exe');
  // Exclusive creation prevents a concurrent run from replacing our binary.
  // An interrupted run may require deleting the stale copy after it exits.
  copyFileSync(original, stable, constants.COPYFILE_EXCL);
  try {
    console.error('Running', stable);
    return run(stable, args);
  } finally {
    unlinkSync(stable);
  }
}

if (process.platform !== 'win32') throw Error('Use cargo test directly on this platform');
const args = process.argv.slice(2);
if (args[0] === '--run-binary') {
  process.exitCode = runTest(args[1], args.slice(2));
} else {
  const runner = JSON.stringify([process.execPath, script, '--run-binary']);
  process.exitCode = run('cargo', ['--config', 'target.x86_64-pc-windows-msvc.runner=' + runner,
    'test', '--locked', ...args]);
}
