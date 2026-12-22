import { readFile } from 'node:fs/promises';

const [file, duration = '28800', mode] = process.argv.slice(2);
if (mode !== undefined && mode !== '--remote') throw Error('Unknown report mode');
const remote = mode === '--remote';
const seconds = Number(duration);
if (!file || !Number.isInteger(seconds) || seconds < 30 || seconds > 28800) {
  throw Error('Expected samples.jsonl and optionally 30 to 28800 seconds');
}
const rows = (await readFile(file, 'utf8')).trim().split('\n').map(line => JSON.parse(line));
const first = rows[0], last = rows.at(-1);
const interval = seconds < 300 ? 10 : 60;
const postInterval = seconds < 300 ? 20 : 300;
const elapsed = last.elapsed - first.elapsed;
const delta = key => last[key] - first[key];
const messages = rows.flatMap(r => r.messageMs === undefined ? [] : [r.messageMs]);
const peak = select => Math.max(...rows.map(select));
const rounded = x => Number(x.toFixed(3));
const summary = values => {
  if (!values.length) return null;
  if (!values.every(Number.isFinite)) throw Error('Invalid measurement');
  values.sort((a, b) => a - b);
  return { min: rounded(values[0]), median: rounded(values[Math.floor(values.length / 2)]),
    p95: rounded(values[Math.ceil(values.length * 0.95) - 1]), max: rounded(values.at(-1)) };
};
const invalid = rows.filter((r, i) => {
  const prior = rows[i - 1];
  return r.healthy !== true || r.failures !== 0 || !Number.isFinite(r.elapsed) ||
    Math.abs(r.elapsed - Math.min(i * interval, seconds)) > interval / 2 ||
    (prior && (r.elapsed <= prior.elapsed || r.bytes <= prior.bytes || r.samples <= prior.samples ||
      r.packets <= prior.packets || r.freezes < prior.freezes)) ||
    r.mics !== 10 || r.audioPaths.length !== 10 || r.audioPaths.some((n, j) => n !== (j === 2 ? 10 : 9)) ||
    r.screens.length !== 2 || r.screens.some((v, j) => !v.playing || v.width !== 1920 || v.height !== 1080 ||
      (prior && !(r.fps[j] > 0))) || (remote
      ? r.dbBytes !== undefined || !Number.isFinite(r.resources?.browserCpuSeconds) ||
        (prior && r.resources.browserCpuSeconds < prior.resources.browserCpuSeconds)
      : !(r.dbBytes > 0));
});
const complete = rows.length === Math.ceil(seconds / interval) + 1 && last.elapsed >= seconds &&
  messages.length === Math.floor(seconds / postInterval) + 1 && last.posts === messages.length;
const resources = {};
for (const name of ['app', 'sfu', 'browser']) {
  if (!first.resources[name]) continue;
  const start = first.resources[name], end = last.resources[name];
  resources[name] = {
    meanCores: elapsed ? rounded((end.CPU - start.CPU) / elapsed) : null,
    peakWorkingBytes: peak(r => r.resources[name].WorkingSet64),
    privateBytesChange: end.PrivateMemorySize64 - start.PrivateMemorySize64,
    handlesChange: end.Handles - start.Handles,
  };
}
console.log(JSON.stringify({
  complete, rows: rows.length, invalid: invalid.length, firstInvalid: invalid[0]?.at,
  seconds: rounded(elapsed), messages: messages.length, messageMs: summary(messages),
  jitterMs: summary(rows.map(r => r.jitterMs)), rttMs: summary(rows.map(r => r.rttMs)),
  fpsByScreen: [0, 1].map(i => summary(rows.slice(1).map(r => r.fps[i]))),
  inboundMbps: elapsed ? rounded(delta('bytes') * 8 / elapsed / 1e6) : null,
  packets: delta('packets'), lost: delta('lost'), concealed: delta('concealed'), audioSamples: delta('samples'),
  startupFreezes: first.freezes, startupFrozenSeconds: first.frozen,
  freezes: delta('freezes'), frozenSeconds: rounded(delta('frozen')),
  peakDbBytes: remote ? null : peak(r => r.dbBytes), resources,
  ...(remote ? { remoteServer: true, browserMeanCores: elapsed
    ? rounded((last.resources.browserCpuSeconds - first.resources.browserCpuSeconds) / elapsed) : null } : {}),
}, null, 2));
if (!complete || invalid.length) process.exitCode = 1;
