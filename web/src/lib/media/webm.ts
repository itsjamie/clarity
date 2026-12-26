/** The parts of a WebM file (RFC 9559) that matter here, by their numbers. */
const id = {
  segment: 0x18538067, seekHead: 0x114d9b74, seek: 0x4dbb, seekId: 0x53ab, seekPosition: 0x53ac,
  info: 0x1549a966, scale: 0x2ad7b1, duration: 0x4489, muxer: 0x4d80, writer: 0x5741,
  tracks: 0x1654ae6b, track: 0xae, trackNumber: 0xd7, trackType: 0x83,
  cluster: 0x1f43b675, timestamp: 0xe7, simpleBlock: 0xa3, group: 0xa0, block: 0xa1, reference: 0xfb,
  cues: 0x1c53bb6b, cuePoint: 0xbb, cueTime: 0xb3, cuePositions: 0xb7, cueTrack: 0xf7, cueCluster: 0xf1,
} as const;
/** The unit of all times is a millisecond, in nanoseconds. Every browser writes it that way. */
const SCALE = 1_000_000;
const PICTURES = 1;

/** A part, with its whole content from `start` to `end`. An open one does not
 * say how large it is. */
interface Part { id: number; from: number; start: number; end: number; open: boolean }
interface Block { track: number; at: number; length: number; key: boolean }
interface Cluster { start: number; end: number; blocks: Block[] }

/**
 * Gives a recording its length and an index.
 *
 * A browser sends the file off while it records, so the file cannot say how long
 * it is, nor where each second begins. Players then show no time, and cannot go
 * to a place in it. This writes both in front of the sound and pictures, which
 * stay as they are, and leaves out which browser it was. `milliseconds` is the
 * real length. A screen that stands still sends no pictures, so `atLeast` is for
 * who knows how long the recording went on. Nothing comes back for a file
 * without sound and pictures, or in which this does not find its way.
 */
export async function indexed(file: Blob, atLeast = 0): Promise<{ file: Blob; milliseconds: number } | undefined> {
  const data = new DataView(await file.arrayBuffer());
  const segment = [...parts(data, 0, data.byteLength)].find(part => part.id === id.segment);
  if (!segment) return;
  const all = [...parts(data, segment.start, segment.end)];
  const [info, tracks] = [id.info, id.tracks].map(wanted => all.find(part => part.id === wanted));
  if (!info || !tracks || number(data, child(data, info, id.scale)) !== SCALE) return;
  const pictures = [...parts(data, tracks.start, tracks.end)].filter(track => number(data, child(data, track, id.trackType)) === PICTURES)
    .map(track => number(data, child(data, track, id.trackNumber)));
  const clusters = all.filter(part => part.id === id.cluster).map(part => cluster(data, part)).filter(({ blocks }) => blocks.length > 0);
  const length = Math.max(atLeast, lengthOf(clusters.flatMap(({ blocks }) => blocks), pictures));
  if (!length || !clusters.length) return;

  const about = element(id.info, element(id.scale, uint(SCALE)), element(id.duration, float(length)),
    element(id.muxer, text('Clarity')), element(id.writer, text('Clarity')));
  const front = (cues: Uint8Array) => {
    // Every number here has the same length whatever it says, so nothing moves
    // once the places are known.
    const places = (at: number) => [[id.info, at], [id.tracks, at + about.length], [id.cues, at + about.length + tracks.end - tracks.from]] as const;
    const seekHead = (at: number) => element(id.seekHead, ...places(at).map(([part, place]) =>
      element(id.seek, element(id.seekId, uint(part)), element(id.seekPosition, uint(place)))));
    return [seekHead(seekHead(0).length), about, slice(data, tracks), cues];
  };
  const index = (first: number) => {
    let place = first;
    return element(id.cues, ...clusters.flatMap(({ start, end, blocks }) => {
      const at = place;
      place += HEAD + end - start;
      const entry = blocks.find(({ track, key }) => key && pictures.includes(track)) ?? (pictures.length ? undefined : blocks[0]);
      return entry ? [element(id.cuePoint, element(id.cueTime, uint(entry.at)),
        element(id.cuePositions, element(id.cueTrack, uint(entry.track)), element(id.cueCluster, uint(at))))] : [];
    }));
  };
  const head = front(index(size(front(index(0)))));
  const body = clusters.flatMap(({ start, end }) => [wide(id.cluster, end - start), file.slice(start, end)]);
  const total = size(head) + clusters.reduce((sum, { start, end }) => sum + HEAD + end - start, 0);
  return {
    file: new Blob([file.slice(0, segment.from), wide(id.segment, total), ...head, ...body] as BlobPart[], { type: file.type }),
    milliseconds: Math.round(length),
  };
}

/** A file from another app may have no index, and then not every browser can
 * seek in it. It gets one here. Any other file stays as it is. */
export async function seekable(file: Blob) {
  const better = file.type.endsWith('/webm') ? await indexed(file).catch(() => undefined) : undefined;
  return better?.file ?? file;
}

// Reading

/** The parts in this place, one after the other. The last one may be cut off. */
function* parts(data: DataView, from: number, end: number) {
  while (from < end) {
    const part = partAt(data, from, end);
    // The size of a cluster was not known when it began. It goes on until the
    // next part of the file, and those have the longest numbers.
    if (part.open && part.id === id.cluster) {
      part.end = part.start;
      while (part.end < end) {
        const next = partAt(data, part.end, end);
        if (next.id > 0xffffff) break;
        part.end = next.end;
      }
    }
    yield part;
    from = part.end;
  }
}

function partAt(data: DataView, from: number, end: number): Part {
  const idWidth = width(data, from);
  let start = from + idWidth;
  const sizeWidth = width(data, start);
  let length = data.getUint8(start) - (1 << (8 - sizeWidth));
  let open = length === (1 << (8 - sizeWidth)) - 1;
  for (let i = 1; i < sizeWidth; i++) {
    const byte = data.getUint8(start + i);
    length = length * 256 + byte;
    open &&= byte === 255;
  }
  start += sizeWidth;
  return { id: bytesToNumber(data, from, idWidth), from, start, end: open ? end : Math.min(end, start + length), open };
}

/** The first bit that is set tells how many bytes a number has. */
function width(data: DataView, at: number) {
  const zeros = Math.clz32(data.getUint8(at)) - 24;
  if (zeros > 7) throw new RangeError('This is no WebM file.');
  return zeros + 1;
}

function bytesToNumber(data: DataView, from: number, count: number) {
  let value = 0;
  for (let i = 0; i < count; i++) value = value * 256 + data.getUint8(from + i);
  return value;
}

const child = (data: DataView, { start, end }: Part, wanted: number) => [...parts(data, start, end)].find(part => part.id === wanted);
const number = (data: DataView, part?: Part) => part && bytesToNumber(data, part.start, part.end - part.start);
const slice = (data: DataView, { from, end }: Part) => new Uint8Array(data.buffer, from, end - from);

function cluster(data: DataView, { start, end }: Part): Cluster {
  let at = 0;
  const blocks: Block[] = [];
  for (const part of parts(data, start, end)) {
    if (part.id === id.timestamp) at = number(data, part)!;
    else if (part.id === id.simpleBlock) blocks.push(block(data, part, at));
    else if (part.id === id.group) {
      const inner = child(data, part, id.block);
      if (inner) blocks.push({ ...block(data, inner, at), key: !child(data, part, id.reference) });
    }
  }
  return { start, end, blocks };
}

function block(data: DataView, { start, end }: Part, cluster: number): Block {
  const head = start + width(data, start);
  const track = bytesToNumber(data, start, head - start) - 2 ** (7 * (head - start));
  return { track, at: cluster + data.getInt16(head), key: (data.getUint8(head + 2) & 0x80) !== 0, length: end > head + 4 ? opusLength(data, head + 3) : 0 };
}

/** How many milliseconds a packet of Opus has (RFC 6716, section 3.1). */
function opusLength(data: DataView, at: number) {
  const first = data.getUint8(at);
  const mode = first >> 3;
  const frame = mode < 12 ? [10, 20, 40, 60][mode & 3]! : mode < 16 ? [10, 20][mode & 1]! : [2.5, 5, 10, 20][mode & 3]!;
  const frames = first & 3;
  return frame * (frames === 0 ? 1 : frames < 3 ? 2 : data.getUint8(at + 1) & 63);
}

/** When the last sound or picture is over. Nothing says how long the last
 * picture stays, so it stays as long as the one before it. */
function lengthOf(blocks: Block[], pictures: (number | undefined)[]) {
  const shown = blocks.filter(({ track }) => pictures.includes(track)).map(({ at }) => at);
  const last = shown.at(-1) ?? 0;
  const heard = blocks.reduce((end, { track, at, length }) => pictures.includes(track) ? end : Math.max(end, at + length), 0);
  return Math.max(heard, last + last - (shown.at(-2) ?? last));
}

// Writing

const uint = (value: number) => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value);
  return bytes;
};
const float = (value: number) => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setFloat64(0, value);
  return bytes;
};
const text = (value: string) => new TextEncoder().encode(value);
const size = (pieces: Uint8Array[]) => pieces.reduce((sum, { length }) => sum + length, 0);

/** The number of a part, without the zeros in front. */
const idBytes = (value: number) => uint(value).subarray(Math.clz32(value) >> 3);

/** The number and the size of a part take this much in front of a cluster. */
const HEAD = 12;

/** Begins a part whose size takes eight bytes, whatever it is. */
function wide(part: number, length: number) {
  const bytes = new Uint8Array(HEAD);
  bytes.set(idBytes(part));
  bytes[4] = 1;
  bytes.set(uint(length), 8);
  return bytes;
}

/** A whole small part. Its size takes four bytes. */
function element(part: number, ...content: Uint8Array[]) {
  const name = idBytes(part);
  const bytes = new Uint8Array(name.length + 4 + size(content));
  bytes.set(name);
  bytes.set(uint(size(content) + 0x10000000), name.length);
  let at = name.length + 4;
  for (const piece of content) {
    bytes.set(piece, at);
    at += piece.length;
  }
  return bytes;
}
