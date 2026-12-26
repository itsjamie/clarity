import type { Emoji } from '@/generated/emoji';
import { layOut, sectionAt } from './emoji-layout';

const some = (count: number): Emoji[] => Array.from({ length: count }, (_, index) => ({ text: String(index), name: '', keywords: '' }));

it('puts as many on a line as fit, and headings between the sections', () => {
  const { cells, heads, height } = layOut([{ name: 'A', emoji: some(9) }, { name: 'B', emoji: some(1) }], 330, 40);
  expect(cells).toHaveLength(10);
  expect(cells[0]).toEqual({ left: 0, top: 32, width: 41.25, height: 40 });
  expect(cells[7]).toMatchObject({ left: 288.75, top: 32 });
  expect(cells[8]).toMatchObject({ left: 0, top: 72 });
  expect(heads).toMatchObject([{ name: 'A', top: 0, first: 0 }, { name: 'B', top: 112, first: 9 }]);
  expect(cells[9]).toMatchObject({ top: 144 });
  expect(height).toBe(184);
});

it('starts results at the top, and keeps a line for the words of an empty section', () => {
  expect(layOut([{ name: '', emoji: some(1) }], 330, 40)).toMatchObject({ height: 40, cells: [{ top: 0 }] });
  expect(layOut([{ name: 'A', emoji: [], hint: 'None yet' }, { name: 'B', emoji: [] }], 330, 40)).toMatchObject({ height: 104, heads: [{ top: 0 }, { top: 72 }] });
  // A list without any width still has one column.
  expect(layOut([{ name: '', emoji: some(2) }], 0, 40).cells[1]).toMatchObject({ left: 0, top: 40 });
});

it('knows the section at the top, and the last one at the end', () => {
  const { heads, height } = layOut([{ name: 'A', emoji: some(40) }, { name: 'B', emoji: some(40) }, { name: 'C', emoji: some(1) }], 320, 40);
  const at = (top: number) => sectionAt(heads, height, { top, width: 320, height: 200 });
  expect(at(0)).toBe(0);
  expect(at(heads[1]!.top - 2)).toBe(0);
  expect(at(heads[1]!.top)).toBe(1);
  expect(at(height - 201.5)).toBe(1);
  expect(at(height - 200)).toBe(2);
});
