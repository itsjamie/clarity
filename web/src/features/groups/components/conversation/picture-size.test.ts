import { drawable, jpegSize, pngSize } from './picture-size';

const bytes = (...values: number[]) => new DataView(new Uint8Array(values).buffer);
const two = (value: number) => [value >> 8, value & 255];
const four = (value: number) => [...two(value >>> 16), ...two(value & 0xffff)];
const png = (width: number, height: number) => [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, ...four(13), 0x49, 0x48, 0x44, 0x52, ...four(width), ...four(height)];
const start = (marker: number, width: number, height: number) => [0xff, marker, ...two(11), 8, ...two(height), ...two(width), 1, 0, 0, 0];
const file = (...values: number[]) => new Blob([new Uint8Array(values)]);

it('reads the size of a PNG from its header', () => {
  expect(pngSize(bytes(...png(2560, 1440)))).toEqual({ width: 2560, height: 1440 });
  expect(pngSize(bytes(...png(2560, 1440).slice(0, 20)))).toBeUndefined();
  expect(pngSize(bytes(0, ...png(2560, 1440)))).toBeUndefined();
});

it('finds the size of a JPEG behind its other parts', () => {
  const exif = [0xff, 0xe1, ...two(6), 1, 2, 3, 4];
  // This one is no start of a picture, though its number is close.
  const tables = [0xff, 0xc4, ...two(9), 0, 0, 1, 0, 1, 0, 0];
  expect(jpegSize(bytes(0xff, 0xd8, ...exif, ...tables, 0xff, ...start(0xc2, 700, 1900)))).toEqual({ width: 700, height: 1900 });
  expect(jpegSize(bytes(0xff, 0xd8, ...exif))).toBeUndefined();
  expect(jpegSize(bytes(0xff, 0xd8, 1, 2, 3, 4, 5, 6, 7, 8, 9))).toBeUndefined();
  expect(jpegSize(bytes(...png(10, 10)))).toBeUndefined();
});

it('draws only what the server accepts, and only as what it says it is', async () => {
  expect(await drawable(file(...png(3000, 2000)), 'png')).toBe(true);
  expect(await drawable(file(...png(3000, 2000)), 'jpeg')).toBe(false);
  expect(await drawable(file(...png(3000, 2000)), 'text')).toBe(false);
  // Too long, too many pixels, or none at all.
  expect(await drawable(file(...png(8193, 1)), 'png')).toBe(false);
  expect(await drawable(file(...png(4000, 3126)), 'png')).toBe(false);
  expect(await drawable(file(...png(0, 100)), 'png')).toBe(false);
  expect(await drawable(file(0xff, 0xd8, ...start(0xc0, 640, 480)), 'jpeg')).toBe(true);
});
