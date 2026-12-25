import { render, screen } from '@testing-library/react';

import examples from '@/generated/qr-examples.json';

import { QrCode } from './qr-code';

/** Fills in what the path draws, row by row. */
function squares(path: string, size: number) {
  const grid = Array.from({ length: size }, () => Array<string>(size).fill('0'));
  for (const [, x, y, length, back] of path.matchAll(/M(\d+) (\d+)h(\d+)v1h-(\d+)z/g)) {
    expect(back).toBe(length);
    grid[Number(y)]!.fill('1', Number(x), Number(x) + Number(length));
  }
  return grid.map(row => row.join(''));
}

describe('QrCode', () => {
  it.each(examples)('draws version $version as one path, sharp and large enough for a camera', ({ text, rows }) => {
    render(<QrCode text={text} label="QR code for linking a device" />);
    const picture = screen.getByRole('img', { name: 'QR code for linking a device' });
    expect(squares(picture.querySelector('path')!.getAttribute('d')!, rows.length)).toEqual(rows);
    // Four squares of white on each side.
    expect(picture).toHaveAttribute('viewBox', `-4 -4 ${rows.length + 8} ${rows.length + 8}`);
    const square = Number(picture.getAttribute('width')) / (rows.length + 8);
    expect(square % 1).toBe(0);
    expect(square * rows.length).toBeGreaterThanOrEqual(200);
    expect(picture.getAttribute('height')).toBe(picture.getAttribute('width'));
  });

  it('draws nothing for a text without room in it', () => {
    const { container } = render(<QrCode text={'a'.repeat(214)} label="QR code" />);
    expect(container).toBeEmptyDOMElement();
  });
});
