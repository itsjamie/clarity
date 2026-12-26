import type { Outcome } from '@/features/groups/session/command-outcome';
import { linkPageTransition, openLinkPage, type LinkPage, type LinkPageEvent } from './link-page-machine';

const code = 'K7QM4RTX9P';
const [first, second] = [Symbol('first'), Symbol('second')];
const from = (state: LinkPage, ...events: LinkPageEvent[]) => events.reduce(linkPageTransition, state);
const link = (ticket = first): LinkPageEvent => ({ kind: 'link', ticket });
const settle = (outcome: Outcome, ticket = first): LinkPageEvent => ({ kind: 'settle', ticket, outcome });
const refused = (error: Extract<Outcome, { kind: 'refused' }>['error']) => settle({ kind: 'refused', error });

const asked = openLinkPage(code);
const typing = from(openLinkPage(null), { kind: 'type', text: ' k7qm4 rtx9p ' });
const linking = from(asked, link());
const over = from(linking, refused('invalidInvite'));
const linked = from(linking, settle({ kind: 'done' }));

describe('The page that links this browser', () => {
  it('asks about the code of a link, and for one where there is none', () => {
    expect(asked).toEqual({ kind: 'asked', code });
    expect(openLinkPage(null)).toEqual({ kind: 'typing', text: '' });
    expect(openLinkPage('')).toEqual({ kind: 'typing', text: '' });
  });

  it('sends the code of the link, or the one that somebody typed', () => {
    expect(linking).toEqual({ kind: 'linking', from: asked, code, ticket: first });
    expect(from(typing, link())).toEqual({ kind: 'linking', from: typing, code, ticket: first });
  });

  it('says what is wrong with the text before it sends anything', () => {
    const wrong = from(typing, { kind: 'type', text: 'K7QM4' }, link());
    expect(wrong).toEqual({ kind: 'typing', text: 'K7QM4', problem: 'That isn’t the whole code. It looks like K7QM4-RTX9P.' });
    expect(from(wrong, { kind: 'type', text: 'K7QM4R' })).toEqual({ kind: 'typing', text: 'K7QM4R' });
    const empty = from(typing, { kind: 'type', text: '  ' });
    expect(from(empty, link())).toBe(empty);
  });

  it('sends once for a double click, and hears only the answer to that', () => {
    expect(from(linking, link(second))).toBe(linking);
    expect(from(linking, { kind: 'type', text: 'other' })).toBe(linking);
    expect(from(linking, settle({ kind: 'done' }, second))).toBe(linking);
    expect(linked).toEqual({ kind: 'linked', from: asked });
  });

  it.each([['invalidInvite', 'over'], ['invalid', 'own']] as const)('is done with the code of a link after %s, and takes another one', (error, why) => {
    const state = from(linking, refused(error));
    expect(state).toEqual({ kind: 'refused', why });
    expect(from(state, link(second))).toBe(state);
    expect(from(state, { kind: 'another' })).toEqual({ kind: 'typing', text: '' });
  });

  it('keeps what was typed when it was refused, so it can be put right', () => {
    const state = from(typing, link(), refused('invalidInvite'));
    expect(state).toEqual({ ...typing, problem: 'This code no longer works. Each one works once, for 10 minutes. Make a new one on the other device.' });
  });

  it.each<[string, Outcome, string]>([
    ['a full account', { kind: 'refused', error: 'limitReached' }, 'The other device is linked with 8 devices already. Remove one there first.'],
    ['an answer that got lost', { kind: 'unconfirmed' }, 'The connection was lost on the way. Try again with the same code.'],
  ])('can use the same code again after %s', (_, outcome, problem) => {
    const back = from(linking, settle(outcome));
    expect(back).toEqual({ kind: 'asked', code, problem });
    expect(from(back, link(second))).toEqual({ kind: 'linking', from: asked, code, ticket: second });
    expect(from(back, link(second), settle({ kind: 'done' }, first))).toMatchObject({ kind: 'linking' });
  });

  it('has nothing left to do once it is linked, and offers no other code before one was refused', () => {
    for (const event of [link(second), settle({ kind: 'unconfirmed' }), { kind: 'another' }, { kind: 'type', text: 'x' }] as const) expect(from(linked, event)).toBe(linked);
    for (const state of [asked, typing, linking]) expect(from(state, { kind: 'another' })).toBe(state);
    for (const state of [asked, over]) {
      expect(from(state, { kind: 'type', text: 'x' })).toBe(state);
      expect(from(state, settle({ kind: 'done' }))).toBe(state);
    }
  });
});
