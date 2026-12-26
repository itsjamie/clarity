/** What a video says about itself. The sides are those on screen, so one taken
 * upright is higher than wide. */
interface Facts { milliseconds: number; width?: number; height?: number }

/** An MP4 or MOV file is a row of boxes, and some have boxes in them. */
interface Box { name: string; from: number; to: number; size: number }

/** The box about the movie is among the first few, also when it comes last. */
const FEW = 50;

/** Reads the length and the size of an MP4 or MOV file. A browser that cannot
 * play one, as with many videos from phones, does not tell them. */
export async function readMp4(file: Blob): Promise<Facts | undefined> {
  for (let at = 0, tries = 0; at + 8 <= file.size && tries < FEW; tries++) {
    const { name, size } = box(new DataView(await file.slice(at, at + 16).arrayBuffer()), 0, file.size - at);
    if (name === 'moov') return movie(new DataView(await file.slice(at, at + size).arrayBuffer()));
    at += size;
  }
}

function movie(data: DataView): Facts {
  let milliseconds = 0, sides: ReturnType<typeof shown>;
  for (const part of inside(data, box(data, 0, data.byteLength))) {
    if (part.name === 'mvhd') milliseconds = length(data, part.from);
    if (part.name === 'trak') for (const { name, from } of inside(data, part)) if (name === 'tkhd') sides ??= shown(data, from);
  }
  return { milliseconds, ...sides };
}

function* inside(data: DataView, { from, to }: Box) {
  for (let at = from; at + 8 <= to;) {
    const next = box(data, at, to - at);
    yield next;
    at += next.size;
  }
}

/** A size of 1 says that a longer number follows, and 0 that this is the last box. */
function box(data: DataView, at: number, left: number): Box {
  const short = data.getUint32(at);
  const size = Math.max(8, short === 1 ? Number(data.getBigUint64(at + 8)) : short || left);
  const name = String.fromCharCode(...[4, 5, 6, 7].map(place => data.getUint8(at + place)));
  return { name, from: at + (short === 1 ? 16 : 8), to: at + Math.min(size, left), size };
}

/** Both headers have a version, and version 1 has longer numbers for times. */
const long = (data: DataView, at: number) => data.getUint8(at) === 1;

function length(data: DataView, at: number) {
  const [units, second] = long(data, at) ? [Number(data.getBigUint64(at + 24)), data.getUint32(at + 20)] : [data.getUint32(at + 16), data.getUint32(at + 12)];
  return 1000 * units / second;
}

/** Sound has no sides. A phone writes them as its sensor lies, and beside them
 * how to turn the picture. */
function shown(data: DataView, at: number) {
  const turn = at + (long(data, at) ? 52 : 40);
  const [width, height] = [data.getUint32(turn + 36), data.getUint32(turn + 40)].map(side => Math.round(side / 65536)) as [number, number];
  if (!width || !height) return;
  const lies = !data.getInt32(turn) && !data.getInt32(turn + 16);
  return lies ? { width: height, height: width } : { width, height };
}
