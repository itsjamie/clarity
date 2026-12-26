import { betweenColons, chosen, suggestionTransition, type Suggestions } from './suggestion-machine';

const closed: Suggestions = { kind: 'closed' };
const type = (state: Suggestions, body: string, cursor = body.length) => suggestionTransition(state, { kind: 'text', body, cursor });
const options = ['a', 'b', 'c'];

describe('the list that typing @ opens', () => {
  it('opens at the start and after a space, and follows the word', () => {
    expect(type(closed, '@')).toEqual({ kind: 'open', sign: '@', start: 0, search: '' });
    const open = type(closed, 'Hi @');
    expect(open).toEqual({ kind: 'open', sign: '@', start: 3, search: '' });
    expect(type(open, 'Hi @ma')).toEqual({ kind: 'open', sign: '@', start: 3, search: 'ma' });
  });

  it('stays closed inside a word, such as an address', () => {
    expect(type(closed, 'me@home')).toBe(closed);
    expect(type(closed, 'Hi')).toBe(closed);
    expect(type(closed, '@ma@')).toBe(closed);
  });

  it('closes when the word or the cursor moves on', () => {
    const open = type(closed, '@ma');
    expect(type(open, '@ma ')).toEqual(closed);
    expect(type(open, '@ma', 0)).toEqual(closed);
  });

  it('moves through the people and wraps around', () => {
    let state = type(closed, '@');
    state = suggestionTransition(state, { kind: 'move', by: 1, options });
    expect(chosen(state, options)).toBe('b');
    state = suggestionTransition(state, { kind: 'move', by: -1, options });
    state = suggestionTransition(state, { kind: 'move', by: -1, options });
    expect(chosen(state, options)).toBe('c');
    expect(suggestionTransition(state, { kind: 'move', by: 1, options: [] })).toBe(state);
    expect(suggestionTransition(closed, { kind: 'move', by: 1, options })).toBe(closed);
  });

  it('keeps the person when others come and go', () => {
    const state = suggestionTransition(type(closed, '@'), { kind: 'point', option: 'b' });
    expect(chosen(state, ['x', 'a', 'b'])).toBe('b');
    expect(chosen(state, ['x', 'a'])).toBe('x');
    expect(suggestionTransition(closed, { kind: 'point', option: 'b' })).toBe(closed);
  });

  it('stays away after Esc until another @', () => {
    const dismissed = suggestionTransition(type(closed, '@m'), { kind: 'dismiss' });
    expect(type(dismissed, '@ma')).toBe(dismissed);
    expect(type(dismissed, '@ma @')).toEqual({ kind: 'open', sign: '@', start: 4, search: '' });
    expect(type(type(dismissed, '@ma '), '@ma')).toEqual({ kind: 'open', sign: '@', start: 0, search: 'ma' });
    expect(suggestionTransition(dismissed, { kind: 'dismiss' })).toBe(dismissed);
  });

  it('closes once someone was picked', () => {
    expect(suggestionTransition(type(closed, '@m'), { kind: 'close' })).toEqual(closed);
  });
});

describe('the list that a colon opens', () => {
  it.each([
    [':jo', 0, 'jo'], ['Hi :jo', 3, 'jo'], ['Hi\n:joy', 3, 'joy'], ['Dinner: :pizza', 8, 'pizza'],
    [':red_heart', 0, 'red_heart'], [':upside-down', 0, 'upside-down'], [':Ça', 0, 'Ça'],
  ])('opens for “%s”', (body, start, search) => {
    expect(type(closed, body)).toEqual({ kind: 'open', sign: ':', start, search });
  });

  it.each([':', ':j', '::', '::jo', ':)', ':-)', ':D', ':/', ':3', ':10', '10:30', 'http://', 'http://ab', 'Re:hello', 'Dinner: fish', '(:jo', ':jo!', ':+1'])('stays closed for “%s”', body => {
    expect(type(closed, body)).toBe(closed);
  });

  it('closes when the word no longer fits, and stays away after Esc for as long as the word is there', () => {
    const open = type(closed, ':jo');
    expect(type(open, ':j')).toEqual(closed);
    expect(type(open, ':jo:')).toEqual(closed);
    const dismissed = suggestionTransition(open, { kind: 'dismiss' });
    expect(type(type(dismissed, ':j'), ':joy')).toBe(dismissed);
    expect(type(dismissed, ':joy :fi')).toEqual({ kind: 'open', sign: ':', start: 5, search: 'fi' });
  });

  it('is another list when the sign changes', () => {
    const people = suggestionTransition(type(closed, '@ma'), { kind: 'point', option: 'b' });
    expect(type(people, ':ma')).toEqual({ kind: 'open', sign: ':', start: 0, search: 'ma' });
  });
});

describe('a second colon', () => {
  it('ends a word that began with one', () => {
    expect(betweenColons(':joy', ':joy:', 5)).toEqual({ start: 0, word: 'joy' });
    expect(betweenColons('Ha :+1 you', 'Ha :+1: you', 7)).toEqual({ start: 3, word: '+1' });
  });

  it.each([
    ['nothing between them', ':', '::', 2],
    ['a time', '10:30', '10:30:', 6],
    ['more than one word', ':red heart', ':red heart:', 11],
    ['another character', ':joy', ':joy!', 5],
    ['text from the clipboard', '', ':joy:', 5],
    ['a character that went away', ':joy: ', ':joy:', 5],
    ['a colon somewhere else', ':joy a', ':joy a:', 7],
  ])('means nothing after %s', (_, before, after, cursor) => {
    expect(betweenColons(before, after, cursor)).toBeUndefined();
  });
});
