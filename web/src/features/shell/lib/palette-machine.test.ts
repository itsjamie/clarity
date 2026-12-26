import { openPalette, paletteTransition as next, selectedIndex } from './palette-machine';

const initialPalette = openPalette('search');

it('opens ready to search, or ready for a pasted link', () => {
  expect(initialPalette).toEqual({ kind: 'search', query: '' });
  expect(openPalette('link')).toEqual(next(initialPalette, { kind: 'join' }));
});

it('keeps the selected result when the list changes around it', () => {
  const row = next(initialPalette, { kind: 'select', id: 'mara' });
  expect(row).toEqual({ kind: 'search', query: '', selected: 'mara' });
  expect(next(row, { kind: 'select', id: 'mara' })).toBe(row);
  expect(selectedIndex(row, [{ id: 'dan' }, { id: 'mara' }])).toBe(1);
  expect(selectedIndex(row, [{ id: 'mara' }, { id: 'dan' }])).toBe(0);
  // It went away, so Enter opens what is now marked, not what took its place.
  expect(selectedIndex(row, [{ id: 'dan' }, { id: 'kim' }])).toBe(0);
  expect(selectedIndex(row, [])).toBe(0);
});

it('returns to the first result on edit', () => {
  const row = next(initialPalette, { kind: 'select', id: 'mara' });
  expect(next(row, { kind: 'edit', query: 'studio' })).toEqual({ kind: 'search', query: 'studio' });
  expect(next(row, { kind: 'reject' })).toBe(row);
});

it('keeps a rejected link editable, then discards it on Back', () => {
  const link = next(initialPalette, { kind: 'join' });
  expect(link).toEqual({ kind: 'link', query: '' });
  const edited = next(link, { kind: 'edit', query: 'bad' });
  expect(next(edited, { kind: 'join' })).toBe(edited);
  const rejected = next(edited, { kind: 'reject' });
  expect(rejected).toEqual({ kind: 'invalid', query: 'bad' });
  expect(next(rejected, { kind: 'reject' })).toBe(rejected);
  expect(next(rejected, { kind: 'select', id: 'mara' })).toBe(rejected);
  expect(next(rejected, { kind: 'edit', query: 'new' })).toEqual({ kind: 'link', query: 'new' });
  for (const state of [rejected, edited]) expect(next(state, { kind: 'back' })).toEqual(initialPalette);
});
