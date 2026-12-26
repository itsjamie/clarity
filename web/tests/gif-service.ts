import { createServer, type ServerResponse } from 'node:http';

// A stand-in for the GIF service on this computer. It draws its GIFs itself, and
// nothing here asks the real one.

/** One GIF that the service has. */
export interface Made {
  /** With `.gif` or `.webp` at the end. What it starts with can say how it behaves: `gone-`, `down-` or `slow-`. */
  name: string;
  title: string;
  width: number;
  height: number;
  /** Whether there is a small picture of it that does not move. */
  still: boolean;
}

const who = ['Cat', 'Dog', 'Otter', 'Penguin', 'Frog', 'Robot', 'Baker', 'Pirate', 'Duck', 'Wizard'];
const what = ['waves', 'dances', 'falls over', 'says thank you', 'eats a very large sandwich', 'is not amused'];
const sizes = [[498, 281], [220, 220], [436, 498], [112, 200], [640, 452], [200, 200], [300, 378], [498, 498], [360, 272], [281, 498], [320, 240]];

/** Enough for three pages. Every fifth has no still, and every seventh is an animated WebP. */
export const usual: Made[] = Array.from({ length: 60 }, (_, index) => {
  const [width = 1, height = 1] = sizes[index % sizes.length]!;
  const title = who[index % who.length]! + ' ' + what[Math.floor(index / who.length)]!;
  return { name: title.toLowerCase().replaceAll(' ', '-') + (index % 7 === 3 ? '.webp' : '.gif'), title, width, height, still: index % 5 !== 4 };
});

export const odd: Made[] = [
  { name: 'wide-1.gif', title: 'Odd train that goes on and on', width: 1600, height: 80, still: true },
  { name: 'high-1.gif', title: 'Odd tower that goes on and on', width: 80, height: 1600, still: true },
  { name: 'small-1.gif', title: 'Odd dot', width: 16, height: 12, still: true },
  { name: 'large-1.gif', title: 'Odd giant', width: 1600, height: 1200, still: false },
  { name: 'untitled-1.webp', title: '', width: 300, height: 200, still: true },
  { name: 'gone-1.gif', title: 'Odd one that is gone', width: 498, height: 280, still: false },
  { name: 'down-1.gif', title: 'Odd one that fails', width: 320, height: 240, still: false },
  { name: 'slow-1.gif', title: 'Odd one that takes its time', width: 360, height: 270, still: false },
];

const PAGE = 24;

export interface GifService {
  /** Path and query of every request, in order. */
  asked: string[];
  /** Answers what waits: `slow-` pictures, and searches with the word `slow`. */
  release: () => void;
  stop: () => Promise<void>;
}

/** Searches look into the titles. The words `down` and `slow` make the answer fail or wait. */
export async function startGifService(port: number, gifs = [...usual, ...odd]): Promise<GifService> {
  const asked: string[] = [];
  let waiting: (() => void)[] = [];
  const server = createServer((request, response) => {
    const url = new URL(request.url!, 'http://127.0.0.1');
    asked.push(url.pathname + url.search);
    const [, kind, name = ''] = /^\/media\/(gifs|thumbnails)\/([\w.-]+)$/.exec(url.pathname) ?? [];
    const words = (url.searchParams.get('q') ?? '').toLowerCase();
    const answer = () => {
      if (kind) return picture(response, gifs.find(gif => kind === 'gifs' ? gif.name === name : gif.still && stem(gif) + '.webp' === name), kind === 'thumbnails');
      if (words.includes('down')) return void response.writeHead(503).end();
      const page = Number(url.searchParams.get('page'));
      const found = words.replaceAll('slow', '').trim() ? gifs.filter(gif => gif.title.toLowerCase().includes(words.replaceAll('slow', '').trim())) : usual;
      response.setHeader('content-type', 'application/json');
      response.end(JSON.stringify({
        data: found.slice((page - 1) * PAGE, page * PAGE).map(gif => ({
          id: stem(gif), title: gif.title, type: 'gif', source: 'made-up', width: gif.width, height: gif.height,
          url: 'https://media.gifsnap.com/gifs/' + gif.name,
          preview_url: 'https://media.gifsnap.com/' + (gif.still ? 'thumbnails/' + stem(gif) + '.webp' : 'gifs/' + gif.name),
        })),
        pagination: { page, limit: PAGE, total: found.length, has_next: page * PAGE < found.length },
      }));
    };
    if (name.startsWith('slow-') || words.includes('slow')) waiting.push(answer); else answer();
  });
  await new Promise<void>((resolve, reject) => { server.once('error', reject).listen(port, '127.0.0.1', resolve); });
  const release = () => { for (const answer of waiting) answer(); waiting = []; };
  return { asked, release, stop: () => { release(); server.closeAllConnections(); return new Promise(resolve => server.close(() => resolve())); } };
}

const stem = (gif: Made) => gif.name.replace(/\.\w+$/, '');

function picture(response: ServerResponse, gif: Made | undefined, still: boolean) {
  if (!gif || gif.name.startsWith('gone-')) return void response.writeHead(404).end();
  if (gif.name.startsWith('down-')) return void response.writeHead(503).end();
  const scale = Math.min(1, 200 / Math.max(gif.width, gif.height));
  response.end(still ? stillWebp({ ...gif, width: Math.ceil(gif.width * scale), height: Math.ceil(gif.height * scale) })
    : gif.name.endsWith('.gif') ? animatedGif(gif) : animatedWebp(gif));
}

// The pictures. A disc goes around on a plain ground, and only the first picture
// has a bright frame, so a test and a person can tell which one stands there.

const FRAMES = 12;
const FRAME_MS = 100;

type Picture = Pick<Made, 'name' | 'width' | 'height'>;

/** Ground, disc, and the bright frame. */
function colors({ name }: Picture) {
  let hash = 7;
  for (const letter of name) hash = (hash * 31 + letter.charCodeAt(0)) >>> 0;
  const part = (shift: number) => 40 + ((hash >>> shift) & 127);
  return [[part(0), part(7), part(14)], [250, 240, 200], [255, 255, 255]] as const;
}

/** Which of the colors every pixel has. */
function pixels({ width, height }: Picture, frame: number) {
  const radius = Math.min(width, height) / 6;
  const turn = frame / FRAMES * 2 * Math.PI;
  const x = width / 2 + Math.cos(turn) * (width / 2 - radius * 1.6), y = height / 2 + Math.sin(turn) * (height / 2 - radius * 1.6);
  const edge = Math.max(1, Math.round(radius / 3));
  const all = new Uint8Array(width * height);
  for (let row = 0, at = 0; row < height; row++) for (let column = 0; column < width; column++, at++) {
    const framed = frame === 0 && (row < edge || column < edge || row >= height - edge || column >= width - edge);
    all[at] = framed ? 2 : (column - x) ** 2 + (row - y) ** 2 < radius ** 2 ? 1 : 0;
  }
  return all;
}

const little = (value: number, bytes: number) => Array.from({ length: bytes }, (_, index) => (value >>> (8 * index)) & 255);

/** Writes numbers of any length in bits, lowest first. */
class Bits {
  bytes: number[] = [];
  private held = 0;
  private count = 0;
  write(value: number, length: number) {
    this.held |= value << this.count;
    for (this.count += length; this.count >= 8; this.count -= 8) { this.bytes.push(this.held & 255); this.held >>>= 8; }
  }
  end() { if (this.count) this.bytes.push(this.held & 255); return this.bytes; }
}

export function animatedGif(gif: Picture) {
  const { width, height } = gif;
  const screen = [...little(width, 2), ...little(height, 2)];
  const parts = [
    Buffer.from('GIF89a'), Buffer.from([...screen, 0xf1, 0, 0, ...colors(gif).flat(), 0, 0, 0]),
    Buffer.from([0x21, 0xff, 11]), Buffer.from('NETSCAPE2.0'), Buffer.from([3, 1, 0, 0, 0]),
  ];
  for (let frame = 0; frame < FRAMES; frame++) {
    parts.push(Buffer.from([0x21, 0xf9, 4, 4, ...little(FRAME_MS / 10, 2), 0, 0, 0x2c, 0, 0, 0, 0, ...screen, 0, 2]));
    const data = lzw(pixels(gif, frame), 2);
    for (let at = 0; at < data.length; at += 255) { const block = data.slice(at, at + 255); parts.push(Buffer.from([block.length, ...block])); }
    parts.push(Buffer.from([0]));
  }
  return Buffer.concat([...parts, Buffer.from([0x3b])]);
}

function lzw(pixels: Uint8Array, depth: number) {
  const clear = 1 << depth;
  const bits = new Bits();
  const known = new Map<number, number>();
  let next = clear + 2, size = depth + 1, code = pixels[0]!;
  bits.write(clear, size);
  for (const pixel of pixels.subarray(1)) {
    const longer = known.get(code * 256 + pixel);
    if (longer !== undefined) { code = longer; continue; }
    bits.write(code, size);
    if (next === 4096) {
      bits.write(clear, size);
      known.clear();
      next = clear + 2;
      size = depth + 1;
    } else {
      if (next >= 1 << size) size++;
      known.set(code * 256 + pixel, next++);
    }
    code = pixel;
  }
  bits.write(code, size);
  bits.write(clear + 1, size);
  return bits.end();
}

export function animatedWebp(gif: Picture) {
  const canvas = [...little(gif.width - 1, 3), ...little(gif.height - 1, 3)];
  const frames = Array.from({ length: FRAMES }, (_, frame) =>
    chunk('ANMF', Buffer.from([0, 0, 0, 0, 0, 0, ...canvas, ...little(FRAME_MS, 3), 2]), lossless(gif, frame)));
  return riff(chunk('VP8X', Buffer.from([2, 0, 0, 0, ...canvas])), chunk('ANIM', Buffer.alloc(6)), ...frames);
}

export const stillWebp = (gif: Picture) => riff(lossless(gif, 0));

/** The simplest picture that this format has: one bit for each pixel and color. */
function lossless(gif: Picture, frame: number) {
  const [ground, disc] = colors(gif);
  const bits = new Bits();
  bits.write(0x2f, 8);
  bits.write(gif.width - 1, 14);
  bits.write(gif.height - 1, 14);
  bits.write(0, 7); // No alpha, version 0, and no transform, cache or groups of codes.
  for (const color of [1, 0, 2]) {
    const pair = [ground[color]!, disc[color]!].sort((a, b) => a - b);
    bits.write(0b111, 3);
    bits.write(pair[0]!, 8);
    bits.write(pair[1]!, 8);
  }
  bits.write(0b101, 3); // Alpha is always 255.
  bits.write(255, 8);
  bits.write(0b0001, 4); // No distances.
  for (const pixel of pixels(gif, frame)) for (const color of [1, 0, 2]) bits.write(Number((pixel ? disc : ground)[color]! > Math.min(ground[color]!, disc[color]!)), 1);
  return chunk('VP8L', Buffer.from(bits.end()));
}

function chunk(name: string, ...parts: Buffer[]) {
  const data = Buffer.concat(parts);
  return Buffer.concat([Buffer.from(name), Buffer.from(little(data.length, 4)), data, Buffer.alloc(data.length % 2)]);
}

const riff = (...chunks: Buffer[]) => chunk('RIFF', Buffer.from('WEBP'), ...chunks);
