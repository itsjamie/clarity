import { indexed, seekable } from './webm';

const SEGMENT = [0x18, 0x53, 0x80, 0x67], INFO = [0x15, 0x49, 0xa9, 0x66], TRACKS = [0x16, 0x54, 0xae, 0x6b], CLUSTER = [0x1f, 0x43, 0xb6, 0x75];
const SEEK_HEAD = [0x11, 0x4d, 0x9b, 0x74], CUES = [0x1c, 0x53, 0xbb, 0x6b], MS = [0x2a, 0xd7, 0xb1, 0x83, 0x0f, 0x42, 0x40];
const header = [0x1a, 0x45, 0xdf, 0xa3, 0x84, 0x42, 0x82, 0x81, 0x77];
/** Chromium keeps sizes short, and Firefox takes eight bytes for each. */
const part = (id: number[], ...content: number[][]) => [...id, 0x80 + content.flat().length, ...content.flat()];
const long = (id: number[], ...content: number[][]) => [...id, 1, 0, 0, 0, 0, 0, 0, content.flat().length, ...content.flat()];
/** Its size was not known when it began. */
const open = (id: number[], ...content: number[][]) => [...id, 1, 255, 255, 255, 255, 255, 255, 255, ...content.flat()];
const track = (number: number, kind: number) => part([0xae], part([0xd7], [number]), part([0x83], [kind]));
const cluster = (at: number, ...blocks: number[][]) => open(CLUSTER, part([0xe7], [at >> 8, at & 255]), ...blocks);
/** Opus in packets of 20 ms, or of 60 ms as Chromium makes them. */
const sound = (at: number, packet: 20 | 60) => part([0xa3], [0x81, at >> 8, at & 255, 0x80, packet === 60 ? 0x18 : 0x08, 7, 7]);
const picture = (at: number, key: boolean) => part([0xa3], [0x82, at >> 8, at & 255, key ? 0x80 : 0, 9, 9, 9]);
const film = (...content: number[][]) => new Blob([new Uint8Array(content.flat())], { type: 'audio/webm' });

interface Part { id: number; from: number; end: number; bytes: Uint8Array }
/** The parts of a file in which every size is known. */
function read(bytes: Uint8Array, from = 0): Part[] {
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const all: Part[] = [];
  for (let at = 0; at < bytes.length;) {
    const wide = (place: number) => Math.clz32(bytes[place]!) - 23;
    const start = at + wide(at), content = start + wide(start);
    const value = (place: number, end: number, first: number) => bytes.slice(place + 1, end).reduce((sum, byte) => sum * 256 + byte, first);
    const end = content + value(start, content, bytes[start]! & ((1 << (8 - wide(start))) - 1));
    all.push({ id: value(at, start, bytes[at]!), from: from + at, end: from + end, bytes: new Uint8Array(data.buffer, data.byteOffset + content, end - content) });
    at = end;
  }
  return all;
}
const uint = (bytes: Uint8Array) => bytes.reduce((sum, byte) => sum * 256 + byte, 0);

async function look(file: Blob) {
  const result = await indexed(file);
  if (!result) return;
  const top = read(new Uint8Array(await result.file.arrayBuffer()));
  const segment = top[1]!;
  const parts = read(segment.bytes);
  const info = read(parts[1]!.bytes);
  const at = new Map(parts.map(({ from, id }) => [from, id]));
  return {
    ...result, parts: parts.map(({ id }) => id.toString(16)),
    duration: new DataView(info[1]!.bytes.slice().buffer).getFloat64(0),
    found: read(parts[0]!.bytes).map(seek => read(seek.bytes)).map(([id, place]) => [uint(id!.bytes), at.get(uint(place!.bytes))]),
    cues: read(parts[3]!.bytes).map(point => read(point.bytes)).map(([time, place]) => {
      const [track, position] = read(place!.bytes);
      return [uint(time!.bytes), uint(track!.bytes), at.get(uint(position!.bytes))?.toString(16)];
    }),
  };
}

it('says how long a voice message of Chromium is, and where each second begins', async () => {
  const second = Array.from({ length: 17 }, (_, n) => sound(n * 60, 60));
  const file = film(header, open(SEGMENT, part(INFO, MS, part([0x4d, 0x80], [67, 104])), part(TRACKS, track(1, 2)),
    cluster(0, ...second), cluster(1020, ...second), cluster(2040, sound(0, 60), sound(60, 60))));
  const seen = (await look(file))!;
  expect(seen).toMatchObject({ milliseconds: 2160, duration: 2160 });
  expect(seen.parts).toEqual(['114d9b74', '1549a966', '1654ae6b', '1c53bb6b', '1f43b675', '1f43b675', '1f43b675']);
  expect(seen.cues).toEqual([[0, 1, '1f43b675'], [1020, 1, '1f43b675'], [2040, 1, '1f43b675']]);
  expect(seen.found).toEqual([[0x1549a966, 0x1549a966], [0x1654ae6b, 0x1654ae6b], [0x1c53bb6b, 0x1c53bb6b]]);
  expect(seen.file.type).toBe('audio/webm');
  // The browser that made it is nobody's business.
  expect(await seen.file.text()).not.toContain('Ch');
});

it('replaces the empty length and index that Firefox leaves behind', async () => {
  const file = film(header, open(SEGMENT, long(SEEK_HEAD), long(INFO, MS, part([0x44, 0x89], [0, 0, 0, 0, 0, 0, 0, 0])), long(TRACKS, track(1, 2)),
    cluster(0, sound(0, 20), sound(20, 20)), cluster(1000, sound(0, 20))));
  const seen = (await look(file))!;
  expect(seen).toMatchObject({ milliseconds: 1020, duration: 1020, cues: [[0, 1, '1f43b675'], [1000, 1, '1f43b675']] });
  // Once more changes nothing.
  const again = (await look(seen.file))!;
  expect(new Uint8Array(await again.file.arrayBuffer())).toEqual(new Uint8Array(await seen.file.arrayBuffer()));
});

it('finds the pictures that a film can begin with, and keeps the last one on screen', async () => {
  const file = film(header, open(SEGMENT, part(INFO, MS), part(TRACKS, track(1, 2), track(2, 1)),
    cluster(0, sound(0, 60), picture(10, true), picture(50, false)), cluster(400, sound(0, 60), picture(20, false)), cluster(800, picture(0, true), picture(40, false)),
    part(CUES, []), part([0x12, 0x54, 0xc3, 0x67], [1, 2])));
  const seen = (await look(file))!;
  expect(seen.cues).toEqual([[10, 2, '1f43b675'], [800, 2, '1f43b675']]);
  expect(seen).toMatchObject({ milliseconds: 880, duration: 880 });
  expect(seen.parts).toHaveLength(7);
  // A screen that stood still for longer sent nothing more.
  expect((await indexed(file, 3000))!.milliseconds).toBe(3000);
});

it('gives an index to a file from another app, and leaves everything else as it is', async () => {
  const raw = film(header, open(SEGMENT, part(INFO, MS), part(TRACKS, track(1, 2)), cluster(0, sound(0, 20))));
  expect(await (await seekable(raw)).arrayBuffer()).toEqual(await (await indexed(raw))!.file.arrayBuffer());
  const foreign = [new Blob([raw], { type: 'video/mp4' }), film([0, 0, 0]), film()];
  for (const file of foreign) expect(await seekable(file)).toBe(file);
});

it('finds its way past any number of clusters without a size', async () => {
  const empty = Array.from({ length: 20_000 }, () => open(CLUSTER));
  const file = film(header, open(SEGMENT, part(INFO, MS), part(TRACKS, track(1, 2)), ...empty, cluster(0, sound(0, 20))));
  expect(await look(file)).toMatchObject({ milliseconds: 20, cues: [[0, 1, '1f43b675']] });
});

it('gives nothing back for a file in which it finds no sound', async () => {
  const front = [part(INFO, MS), part(TRACKS, track(1, 2))];
  expect(await indexed(film(header, open(SEGMENT, ...front)), 1000)).toBeUndefined();
  expect(await indexed(film(header, open(SEGMENT, ...front, cluster(0))))).toBeUndefined();
  expect(await indexed(film(header))).toBeUndefined();
  expect(await indexed(film())).toBeUndefined();
  await expect(indexed(film([0, 0, 0]))).rejects.toThrow(RangeError);
});
