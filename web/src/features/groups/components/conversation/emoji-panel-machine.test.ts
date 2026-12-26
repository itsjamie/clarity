import { chosenIn, emojiPanelTransition, isFull, type EmojiPanelEvent, type EmojiPanelState } from './emoji-panel-machine';

const picking: EmojiPanelState = { kind: 'picking', text: '' };
const run = (state: EmojiPanelState, ...events: EmojiPanelEvent[]) => events.reduce(emojiPanelTransition, state);
const edit = (...chosen: string[]) => run(picking, { kind: 'edit', places: 5, chosen });
const fill = (emoji: string) => ({ kind: 'fill', emoji }) as const;
const placesOf = (state: EmojiPanelState) => state.kind === 'editing' ? state.places : [];

it('searches while it picks and while it edits', () => {
  expect(run(picking, { kind: 'search', text: 'bear' })).toEqual({ kind: 'picking', text: 'bear' });
  expect(run(edit('👍'), { kind: 'search', text: 'bear' })).toMatchObject({ kind: 'editing', text: 'bear' });
  expect(run(picking, { kind: 'search', text: '' })).toBe(picking);
});

it('starts with what was chosen, and leaves the search behind on both ways', () => {
  expect(run({ kind: 'picking', text: 'bear' }, { kind: 'edit', places: 5, chosen: ['👍', '🐻'] }))
    .toEqual({ kind: 'editing', text: '', places: ['👍', '🐻', undefined, undefined, undefined] });
  expect(run(edit('👍'), { kind: 'search', text: 'bear' }, { kind: 'done' })).toEqual(picking);
});

it('fills the first free place, and moves nothing when one is taken out', () => {
  const state = run(edit('👍', '❤️', '😂'), { kind: 'empty', place: 1 });
  expect(placesOf(state)).toEqual(['👍', undefined, '😂', undefined, undefined]);
  expect(chosenIn(placesOf(state))).toEqual(['👍', '😂']);
  expect(placesOf(run(state, fill('🐻'), fill('🎉')))).toEqual(['👍', '🐻', '😂', '🎉', undefined]);
});

it('takes no sixth one and none twice', () => {
  const full = run(edit('👍', '❤️', '😂'), fill('🐻'), fill('🎉'));
  expect(isFull(placesOf(full))).toBe(true);
  expect(run(full, fill('🚀'))).toBe(full);
  expect(placesOf(run(full, { kind: 'empty', place: 4 }, fill('🚀'))).at(-1)).toBe('🚀');
  const some = edit('👍');
  expect(isFull(placesOf(some))).toBe(false);
  expect(run(some, fill('👍'))).toBe(some);
});

it('ignores what does not fit its state', () => {
  for (const event of [fill('👍'), { kind: 'empty', place: 0 }, { kind: 'done' }] as const) expect(run(picking, event)).toBe(picking);
  const state = edit('👍');
  expect(run(state, { kind: 'empty', place: 3 })).toBe(state);
  expect(run(state, { kind: 'edit', places: 5, chosen: ['🐻'] })).toBe(state);
});
