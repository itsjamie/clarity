import { readMp4 } from './mp4';

const number = (...values: number[]) => values.flatMap(value => [value >>> 24, (value >>> 16) & 255, (value >>> 8) & 255, value & 255]);
const box = (name: string, ...content: number[]) => [...number(8 + content.length), ...[...name].map(letter => letter.charCodeAt(0)), ...content];
const upright = [1, 0, 0, 0, 1, 0, 0, 0, 1], turned = [0, 1, 0, -1, 0, 0, 0, 0, 1];
/** Lasts 83,823 of 10,000 parts of a second. */
const header = box('mvhd', ...number(0, 0, 0, 10_000, 83_823), ...Array<number>(80).fill(0));
const track = (width: number, height: number, matrix = upright) => box('trak', ...box('tkhd', ...number(7, 0, 0, 1, 0, 83_823, 0, 0, 0, 0, ...matrix, width * 65536, height * 65536)));
const start = box('ftyp', ...number(0, 0));
const file = (...boxes: number[][]) => new Blob([Uint8Array.from(boxes.flat())]);

it('reads the length and the size, wherever the box about the movie is', async () => {
  const movie = box('moov', ...header, ...track(0, 0), ...track(1920, 1080), ...track(320, 180));
  const facts = { milliseconds: 8382.3, width: 1920, height: 1080 };
  expect(await readMp4(file(start, movie, box('mdat', 1, 2, 3)))).toEqual(facts);
  expect(await readMp4(file(start, box('mdat', 1, 2, 3), movie))).toEqual(facts);
});

it('gives the sides of a phone held upright as they are on screen', async () => {
  expect(await readMp4(file(box('moov', ...header, ...track(1920, 1080, turned))))).toMatchObject({ width: 1080, height: 1920 });
});

it('knows the longer numbers of newer files', async () => {
  const long = box('mvhd', ...number(0x01000000, 0, 0, 0, 0, 1000, 0, 65_000), ...Array<number>(80).fill(0));
  const sides = box('trak', ...box('tkhd', ...number(0x01000007, 0, 0, 0, 0, 1, 0, 0, 65_000, 0, 0, 0, 0, ...upright, 640 * 65536, 360 * 65536)));
  const content = [...long, ...sides];
  const movie = [...number(1), ...[...'moov'].map(letter => letter.charCodeAt(0)), ...number(0, 16 + content.length), ...content];
  expect(await readMp4(file(start, movie))).toEqual({ milliseconds: 65_000, width: 640, height: 360 });
});

it('finds nothing in something else', async () => {
  expect(await readMp4(new Blob(['This is no video, whatever its name says.']))).toBeUndefined();
  expect(await readMp4(file(Array<number>(8000).fill(0)))).toBeUndefined();
  expect(await readMp4(new Blob([]))).toBeUndefined();
});
