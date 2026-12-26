import type { Wish } from './channel-machine';
import type { Outcome } from './command-outcome';
import { reactionTransition, type ReactionState } from './reaction-machine';

const still: ReactionState = { kind: 'still' };
const first = Symbol('first'), second = Symbol('second');
const add = (emoji: string): Wish => ({ emoji, active: true });
const remove = (emoji: string): Wish => ({ emoji, active: false });
/** Several presses before any answer. */
const pressed = (wishes: Wish[], single = false, from: ReactionState = still) => wishes.reduce<ReactionState>((state, wish, index) =>
  reactionTransition(state, { kind: 'press', ticket: index === 0 ? first : Symbol(), wish, single }), from);
const settle = (state: ReactionState, outcome: Outcome = { kind: 'done' }, ticket = first) =>
  reactionTransition(state, { kind: 'settle', ticket, outcome, next: second });
const refused: Outcome = { kind: 'refused', error: 'limitReached' };
const busy: Outcome = { kind: 'refused', error: 'unavailable' };

it('sends a press at once, and rests when the server has it', () => {
  const state = pressed([add('👍')]);
  expect(state).toEqual({ kind: 'sending', ticket: first, sent: add('👍'), waiting: [] });
  expect(settle(state)).toEqual(still);
});

it('ends where the last of several quick presses says', () => {
  const twice = pressed([add('👍'), remove('👍')]);
  expect(twice).toMatchObject({ sent: add('👍'), waiting: [remove('👍')] });
  expect(settle(twice)).toEqual({ kind: 'sending', ticket: second, sent: remove('👍'), waiting: [] });
  expect(settle(settle(twice), { kind: 'done' }, second)).toEqual(still);
  // The third press asks for what is on its way already.
  expect(settle(pressed([add('👍'), remove('👍'), add('👍')]))).toEqual(still);
});

it('sends other emoji one after the other', () => {
  const state = pressed([add('👍'), add('🎉'), remove('🐻')]);
  expect(state).toMatchObject({ sent: add('👍'), waiting: [add('🎉'), remove('🐻')] });
  expect(settle(state)).toMatchObject({ ticket: second, sent: add('🎉'), waiting: [remove('🐻')] });
});

it('sends nothing about an emoji that was taken back while it waited', () => {
  expect(pressed([add('👍'), add('🎉'), remove('🐻'), remove('🎉')])).toMatchObject({ sent: add('👍'), waiting: [remove('🐻')] });
  expect(settle(pressed([add('👍'), remove('🎉'), add('🎉')]))).toEqual(still);
});

it('keeps only the last press where everyone has a single reaction', () => {
  expect(pressed([add('👍'), add('🎉'), add('😂')], true)).toMatchObject({ sent: add('👍'), waiting: [add('😂')] });
  expect(settle(pressed([add('👍'), add('🎉'), add('👍')], true))).toEqual(still);
});

it('goes on after a refusal that is about one emoji, and tells of it at the end', () => {
  const state = settle(pressed([add('👍'), add('🎉'), remove('👍'), add('🐻')]), refused);
  expect(state).toEqual({ kind: 'sending', ticket: second, sent: add('🎉'), waiting: [add('🐻')], refused: { wishes: [add('👍')], outcome: refused } });
  const last = settle(state, { kind: 'done' }, second);
  expect(last).toMatchObject({ kind: 'sending', sent: add('🐻'), waiting: [] });
  expect(settle(last, { kind: 'done' }, second)).toEqual({ kind: 'failed', wishes: [add('👍')], outcome: refused });
  // Nothing is lost when the server has no time for the rest.
  expect(settle(state, busy, second)).toEqual({ kind: 'failed', wishes: [add('👍'), add('🎉'), add('🐻')], outcome: busy });
  expect(settle(pressed([add('👍')]), refused)).toEqual({ kind: 'failed', wishes: [add('👍')], outcome: refused });
});

it('takes back everything that was not confirmed, and sends it again on request', () => {
  const failed = settle(pressed([add('👍'), add('🎉')]), busy);
  expect(failed).toEqual({ kind: 'failed', wishes: [add('👍'), add('🎉')], outcome: busy });
  expect(reactionTransition(failed, { kind: 'retry', ticket: second })).toEqual({ kind: 'sending', ticket: second, sent: add('👍'), waiting: [add('🎉')] });
  expect(reactionTransition(failed, { kind: 'clear' })).toEqual(still);
  expect(pressed([add('🐻')], false, failed)).toEqual({ kind: 'sending', ticket: first, sent: add('🐻'), waiting: [] });
});

it('ignores an outcome that is no longer awaited, and what does not fit its state', () => {
  const sending = pressed([add('👍')]);
  expect(settle(sending, refused, second)).toBe(sending);
  expect(settle(still)).toBe(still);
  const failed = settle(sending, refused);
  expect(settle(failed)).toBe(failed);
  for (const kind of ['clear', 'retry'] as const) for (const state of [still, sending]) {
    expect(reactionTransition(state, { kind, ticket: second })).toBe(state);
  }
});
