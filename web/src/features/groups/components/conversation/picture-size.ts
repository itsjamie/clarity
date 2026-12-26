import type { FileKind, MediaKind } from '@/generated/protocol';

/** What the server accepts. Nothing larger is ever decoded here either. */
const SIDE = 8192;
const PIXELS = 12_500_000;

/** Whether a file is the kind of picture it says, in a size to draw. */
export async function drawable(file: Blob, kind: FileKind | MediaKind) {
  const data = new DataView(await file.arrayBuffer());
  const size = kind === 'png' ? pngSize(data) : kind === 'jpeg' ? jpegSize(data) : undefined;
  return !!size && size.width > 0 && size.height > 0 && size.width <= SIDE && size.height <= SIDE && size.width * size.height <= PIXELS;
}

interface Size { width: number; height: number }

/** The first part of a PNG is its header. */
export function pngSize(data: DataView): Size | undefined {
  if (data.byteLength < 24 || data.getUint32(0) !== 0x89504e47 || data.getUint32(4) !== 0x0d0a1a0a || data.getUint32(12) !== 0x49484452) return;
  return { width: data.getUint32(16), height: data.getUint32(20) };
}

/** A JPEG is a row of parts. One of them starts the picture and has its size. */
export function jpegSize(data: DataView): Size | undefined {
  if (data.byteLength < 4 || data.getUint16(0) !== 0xffd8) return;
  let at = 2;
  while (at + 9 <= data.byteLength) {
    if (data.getUint8(at) !== 0xff) return;
    const marker = data.getUint8(at + 1);
    if (marker === 0xff) { at++; continue; }
    // C4, C8 and CC are in the same range and are something else.
    if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
      return { height: data.getUint16(at + 5), width: data.getUint16(at + 7) };
    }
    const alone = marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8);
    at += alone ? 2 : 2 + data.getUint16(at + 2);
  }
}
