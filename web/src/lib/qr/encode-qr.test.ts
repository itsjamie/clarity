import examples from '@/generated/qr-examples.json';
import { correction, encodeQr, linePenalty, withCheck } from './encode-qr';

describe('QR codes', () => {
  it.each(examples)('draws version $version with mask $mask like the example', ({ text, version, mask, rows }) => {
    const code = encodeQr(text)!;
    expect(code.version).toBe(version);
    expect(code.mask).toBe(mask);
    expect(code.rows.map(row => row.map(Number).join(''))).toEqual(rows);
  });

  it('takes the smallest version with room for the text, and says no to a text that is too long', () => {
    [14, 26, 42, 62, 84, 106, 122, 152, 180, 213].forEach((length, index) => {
      const full = encodeQr('a'.repeat(length))!;
      expect(full.version).toBe(index + 1);
      expect(full.rows).toHaveLength(21 + 4 * index);
      expect(full.rows.every(row => row.length === full.rows.length)).toBe(true);
      expect(encodeQr('a'.repeat(length + 1))?.version).toBe(index < 9 ? index + 2 : undefined);
    });
    expect(encodeQr('')!.version).toBe(1);
  });

  // Worked examples that are printed in many places.
  it('adds the check bits of the standard', () => {
    expect(withCheck(5, 0x537) ^ 0x5412).toBe(0b100000011001110);
    expect(withCheck(7, 0x1f25)).toBe(0b000111110010010100);
    expect(correction([32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17], 10))
      .toEqual([196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
  });

  it.each([
    ['0101010101', 0], ['1111011110', 0], ['1111101010', 3], ['1111111000', 5],
    // A big square, with the border as light on both of its sides.
    ['1011101', 80], ['11010111010011', 0], ['110101110100001', 40], ['110010111010011', 0],
  ])('counts %s as misleading by %i', (line, much) => {
    expect(linePenalty([...line].map(dark => dark === '1'))).toBe(much);
  });
});
