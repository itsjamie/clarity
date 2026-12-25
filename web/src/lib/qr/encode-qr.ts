/** A picture for a camera, row by row and true where it is dark. The white
 * border is not part of it. */
export interface QrCode {
  version: number;
  mask: number;
  rows: boolean[][];
}

/** How each version splits its bytes: those for error correction in a block,
 * the number of blocks and the bytes of data in one of them. The blocks counted
 * last have one more byte of data. */
const BLOCKS: ReadonlyArray<readonly [extra: number, short: number, size: number, long: number]> = [
  [10, 1, 16, 0], [16, 1, 28, 0], [26, 1, 44, 0], [18, 2, 32, 0], [24, 2, 43, 0],
  [16, 4, 27, 0], [18, 4, 31, 0], [22, 2, 38, 2], [22, 3, 36, 2], [26, 4, 43, 1],
];

/** The rows and columns where the small squares of each version have their
 * centers. */
const SQUARES: ReadonlyArray<readonly number[]> = [
  [], [6, 18], [6, 22], [6, 26], [6, 30], [6, 34], [6, 22, 38], [6, 24, 42], [6, 26, 46], [6, 28, 50],
];

/** Where a mask swaps dark and light. */
const MASKS: ReadonlyArray<(row: number, column: number) => boolean> = [
  (row, column) => (row + column) % 2 === 0,
  row => row % 2 === 0,
  (_, column) => column % 3 === 0,
  (row, column) => (row + column) % 3 === 0,
  (row, column) => (Math.floor(row / 2) + Math.floor(column / 3)) % 2 === 0,
  (row, column) => row * column % 2 + row * column % 3 === 0,
  (row, column) => (row * column % 2 + row * column % 3) % 2 === 0,
  (row, column) => ((row + column) % 2 + row * column % 3) % 2 === 0,
];

const range = (length: number) => Array.from({ length }, (_, index) => index);

/** Draws a QR code the one way that Clarity needs: UTF-8, error correction M,
 * the smallest version from 1 to 10. The rules are those of ISO/IEC 18004. A
 * text of more than 213 bytes has no room. */
export function encodeQr(text: string): QrCode | null {
  const bytes = new TextEncoder().encode(text);
  for (let version = 1; version <= BLOCKS.length; version += 1) {
    const data = withPadding(version, bytes);
    if (!data) continue;
    const all = withCorrection(version, data);
    const codes = MASKS.map((_, mask) => ({ version, mask, rows: draw(version, all, mask) }));
    const penalties = codes.map(code => penalty(code.rows));
    // The first of the best ones, as the standard asks for.
    return codes[penalties.indexOf(Math.min(...penalties))]!;
  }
  return null;
}

/** The text with its length in front and padding behind, if it fits. */
function withPadding(version: number, text: Uint8Array): number[] | null {
  const [, short, size, long] = BLOCKS[version - 1]!;
  const capacity = (short + long) * size + long;
  // The kind of data takes half a byte, so everything behind it is shifted by
  // that much. The end mark takes the other half.
  const length = version < 10 ? [text.length] : [text.length >> 8, text.length & 255];
  const halves = [4, ...[...length, ...text].flatMap(byte => [byte >> 4, byte & 15]), 0];
  const data = range(halves.length / 2).map(at => halves[at * 2]! << 4 | halves[at * 2 + 1]!);
  if (data.length > capacity) return null;
  return [...data, ...range(capacity - data.length).map(at => at % 2 ? 0x11 : 0xec)];
}

/** Weaves the blocks together: the first byte of each, then the second, and
 * after the data the error correction in the same way. */
function withCorrection(version: number, data: number[]): number[] {
  const [extra, short, size, long] = BLOCKS[version - 1]!;
  const blocks = range(short + long).map(at => {
    const from = at * size + Math.max(0, at - short);
    return data.slice(from, from + size + (at < short ? 0 : 1));
  });
  const checks = blocks.map(block => correction(block, extra));
  return [
    ...range(size + 1).flatMap(at => blocks.flatMap(block => block.slice(at, at + 1))),
    ...range(extra).flatMap(at => checks.map(check => check[at]!)),
  ];
}

/** Reed-Solomon: the rest of a division by the polynomial whose roots are the
 * first powers of two. */
export function correction(data: readonly number[], length: number): number[] {
  let root = 1;
  const divisor = range(length).reduce<number[]>(factors => {
    const by = root;
    root = multiply(root, 2);
    return [...factors, 0].map((factor, at) => factor ^ multiply(factors[at - 1] ?? 0, by));
  }, [1]);
  const rest = [...data, ...range(length).map(() => 0)];
  data.forEach((_, at) => {
    const factor = rest[at]!;
    divisor.forEach((by, behind) => { rest[at + behind]! ^= multiply(by, factor); });
  });
  return rest.slice(data.length);
}

/** In the field of 256 numbers that QR codes use. */
function multiply(a: number, b: number): number {
  let product = 0;
  for (let bit = 7; bit >= 0; bit -= 1) {
    product = product << 1 ^ (product >> 7) * 0x11d ^ (b >> bit & 1) * a;
  }
  return product;
}

function draw(version: number, bytes: number[], mask: number): boolean[][] {
  const size = 17 + 4 * version;
  // The dotted lines between the big squares come first. What is empty after
  // all the patterns belongs to the text.
  const grid: Array<Array<boolean | undefined>> = range(size).map(row => range(size).map(column =>
    row === 6 || column === 6 ? (row + column) % 2 === 0 : undefined));
  const put = (row: number, column: number, dark: boolean) => { grid[row]![column] = dark; };
  const square = (row: number, column: number, radius: number, light: number[]) => {
    for (let down = -radius; down <= radius; down += 1) {
      for (let right = -radius; right <= radius; right += 1) {
        const ring = Math.max(Math.abs(down), Math.abs(right));
        if (grid[row + down] && column + right >= 0 && column + right < size) put(row + down, column + right, !light.includes(ring));
      }
    }
  };
  // The big squares have a white line around them.
  for (const [row, column] of [[3, 3], [3, size - 4], [size - 4, 3]] as const) square(row, column, 4, [2, 4]);
  const centers = SQUARES[version - 1]!;
  for (const row of centers) {
    for (const column of centers) {
      // The other three corners have big squares.
      const [near, far] = [Math.min(row, column), Math.max(row, column)];
      if (near > 6 || (far > 6 && far < size - 7)) square(row, column, 2, [1]);
    }
  }
  // Level M is 0, so this is only the mask.
  const format = withCheck(mask, 0x537) ^ 0x5412;
  for (const at of range(15)) {
    const dark = (format >> at & 1) === 1;
    if (at < 8) put(at < 6 ? at : at + 1, 8, dark);
    else put(8, at === 8 ? 7 : 14 - at, dark);
    if (at < 8) put(8, size - 1 - at, dark);
    else put(size - 15 + at, 8, dark);
  }
  put(size - 8, 8, true);
  if (version >= 7) {
    const bits = withCheck(version, 0x1f25);
    for (const at of range(18)) {
      const [near, far, dark] = [Math.floor(at / 3), size - 11 + at % 3, (bits >> at & 1) === 1];
      put(near, far, dark);
      put(far, near, dark);
    }
  }

  // The bits run up and down in stripes of two, from the right. The stripes
  // leave out the dotted line. Some versions have a few places more than bits.
  const columns = range(size).reverse().filter(column => column !== 6);
  let next = 0;
  for (const column of columns.filter((_, at) => at % 2 === 0)) {
    const upwards = columns.indexOf(column) % 4 === 0;
    for (const step of range(size)) {
      const row = upwards ? size - 1 - step : step;
      for (const place of [column, columns[columns.indexOf(column) + 1]!]) {
        if (grid[row]![place] !== undefined) continue;
        const bit = (bytes[next >> 3] ?? 0) >> (7 - next % 8) & 1;
        next += 1;
        put(row, place, (bit === 1) !== MASKS[mask]!(row, place));
      }
    }
  }
  return grid.map(row => row.map(dark => dark === true));
}

/** Puts the check bits behind a value: the rest of a division by `divisor`. */
export function withCheck(value: number, divisor: number): number {
  const length = 31 - Math.clz32(divisor);
  let rest = value << length;
  for (let at = 5; at >= 0; at -= 1) if (rest >> (length + at) & 1) rest ^= divisor << at;
  return value << length | rest;
}

/** How hard a picture is to read for a camera. */
function penalty(rows: boolean[][]): number {
  const columns = rows.map((_, column) => rows.map(row => row[column]!));
  const lines = [...rows, ...columns].reduce((sum, line) => sum + linePenalty(line), 0);
  // Every square of two by two in one color.
  let squares = 0;
  rows.slice(1).forEach((below, row) => {
    for (let at = 1; at < below.length; at += 1) {
      const color = below[at];
      if (below[at - 1] === color && rows[row]![at] === color && rows[row]![at - 1] === color) squares += 1;
    }
  });
  // Every full step of 5% away from as much dark as light.
  const area = rows.length ** 2;
  const dark = rows.flat().filter(Boolean).length;
  const steps = Math.ceil(Math.abs(dark * 20 - area * 10) / area) - 1;
  return lines + squares * 3 + steps * 10;
}

export function linePenalty(line: readonly boolean[]): number {
  // The lengths of light and dark in turn. Light is first and last, even if it
  // is 0.
  const runs = [0];
  let color = false;
  for (const dark of line) {
    if (dark !== color) runs.push(0);
    color = dark;
    runs[runs.length - 1]! += 1;
  }
  if (color) runs.push(0);
  const long = runs.filter(run => run >= 5).reduce((sum, run) => sum + run - 2, 0);
  // What looks like a line through a big square: 1, 1, 3, 1, 1 with 4 of light
  // on one side. The white border counts as light.
  runs[0]! += line.length;
  runs[runs.length - 1]! += line.length;
  let alike = 0;
  for (let at = 0; at + 6 < runs.length; at += 2) {
    const [before, one, two, three, four, five, after] = runs.slice(at, at + 7) as [number, number, number, number, number, number, number];
    if (two !== one || three !== one * 3 || four !== one || five !== one) continue;
    if (before >= one * 4 && after >= one) alike += 1;
    if (after >= one * 4 && before >= one) alike += 1;
  }
  return long + alike * 40;
}
