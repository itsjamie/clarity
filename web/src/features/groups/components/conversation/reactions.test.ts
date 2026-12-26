import type { ChannelMessage } from '@/generated/protocol';
import { countOf, isFull, shownReactions, steady, whoReacted, type ShownReaction } from './reactions';

const you = 'you';
const add = (emoji: string) => ({ emoji, active: true }), remove = (emoji: string) => ({ emoji, active: false });
const message: ChannelMessage = { id: 'm', author: 'a', body: 'b', sentAt: 1, revision: 0, reactions: [] };
const shows = (shown: ShownReaction[]) => shown.map(reaction => reaction.emoji + countOf(reaction) + (reaction.mine ? ' mine' : '') + (reaction.pending ? ' pending' : ''));

describe('on a server that takes every emoji', () => {
  const page = { ...message, emojiReactions: [{ emoji: '🐻', by: ['mara', you] }, { emoji: '👍', by: ['dan'] }, { emoji: '🎉', by: [you] }] };
  const after = (...wishes: ReturnType<typeof add>[]) => shows(shownReactions(page, you, wishes));

  it('keeps the order of the server, and says which are yours', () => {
    expect(after()).toEqual(['🐻2 mine', '👍1', '🎉1 mine']);
    expect(shownReactions(page, you, [])[0]).toEqual({ emoji: '🐻', mine: true, others: ['mara'] });
    expect(shownReactions({ ...page, emojiReactions: [] }, you, [])).toEqual([]);
  });

  it('counts a press before the server has it, and puts a new emoji at the end', () => {
    expect(after(add('👍'))).toEqual(['🐻2 mine', '👍2 mine pending', '🎉1 mine']);
    expect(after(add('🚀'), add('👍'))).toEqual(['🐻2 mine', '👍2 mine pending', '🎉1 mine', '🚀1 mine pending']);
    expect(after(remove('🐻'))).toEqual(['🐻1 pending', '👍1', '🎉1 mine']);
  });

  it('keeps the place of one that nobody has anymore until the server knows', () => {
    expect(after(remove('🎉'))).toEqual(['🐻2 mine', '👍1', '🎉0 pending']);
    expect(after(add('🚀'), remove('🚀'))).toEqual(['🐻2 mine', '👍1', '🎉1 mine', '🚀0 pending']);
    expect(after(remove('🎉'), add('🎉'))).toEqual(['🐻2 mine', '👍1', '🎉1 mine pending']);
  });

  it('keeps everything where it was while someone presses, and puts what is new behind it', () => {
    const now = shownReactions({ ...page, emojiReactions: [{ emoji: '🚀', by: ['dan'] }, { emoji: '🎉', by: [you] }, { emoji: '🐻', by: [you] }] }, you, []);
    expect(shows(steady(now, ['🐻', '👍', '🎉']))).toEqual(['🐻1 mine', '👍0 pending', '🎉1 mine', '🚀1']);
    expect(isFull(steady(now, ['🐻', '👍', '🎉']))).toBe(false);
    expect(steady(now, [])).toEqual(now);
  });

  it('changes nothing for a press that the page has already', () => {
    expect(after(add('🐻'), remove('👍'))).toEqual(after());
  });

  it('is full with twenty different ones, and one that is on its way out no longer counts', () => {
    const many = { ...page, emojiReactions: [...'😀😃😄😁😆😅🤣😂🙂🙃🫠😉😊😇🥰😍🤩😘😗😚'].map(emoji => ({ emoji, by: [you] })) };
    expect(isFull(shownReactions(many, you, []))).toBe(true);
    expect(isFull(shownReactions(many, you, [remove('😀')]))).toBe(false);
    expect(isFull(shownReactions(page, you, []))).toBe(false);
  });
});

describe('on a server that knows five', () => {
  const page: ChannelMessage = { ...message, reactions: [{ reaction: 'laugh', count: 1, mine: false }, { reaction: 'like', count: 3, mine: true }, { reaction: 'surprised', count: 1, mine: false }] };
  const after = (...wishes: ReturnType<typeof add>[]) => shows(shownReactions(page, you, wishes));

  it('shows its counts, and nothing that nobody chose', () => {
    expect(after()).toEqual(['👍3 mine', '😂1', '😮1']);
    expect(shownReactions({ ...message, reactions: undefined }, you, [])).toEqual([]);
  });

  it('moves the one reaction that everyone has, and each of the five has a place', () => {
    expect(after(add('😂'))).toEqual(['👍2 pending', '😂2 mine pending', '😮1']);
    expect(after(add('❤️'))).toEqual(['👍2 pending', '❤️1 mine pending', '😂1', '😮1']);
    expect(after(remove('👍'))).toEqual(['👍2 pending', '😂1', '😮1']);
    expect(after(add('😂'), add('😮'))).toEqual(['👍2 pending', '😂1 pending', '😮2 mine pending']);
  });
});

describe('who reacted', () => {
  const nameOf = (code: string) => code.charAt(0).toUpperCase() + code.slice(1);
  const who = (mine: boolean, others: readonly string[] | number) => whoReacted({ emoji: '👍', mine, others }, nameOf);

  it('names you first, and then the others in the order of the server', () => {
    expect(who(true, ['mara', 'dan'])).toEqual(['You', 'Mara', 'Dan']);
    expect(who(false, ['mara'])).toEqual(['Mara']);
    expect(who(true, [])).toEqual(['You']);
  });

  it('names eight people, and says how many more there are', () => {
    const others = [...'abcdefghijk'];
    expect(who(true, others)).toEqual(['You', 'A', 'B', 'C', 'D', 'E', 'F', 'G', '4 more']);
    expect(who(false, others.slice(0, 8))).toEqual(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H']);
    expect(who(false, others.slice(0, 9)).at(-1)).toBe('1 more');
  });

  it('gives the number where the server names nobody', () => {
    expect([who(true, 0), who(true, 1), who(true, 2), who(false, 1), who(false, 3)])
      .toEqual([['You'], ['You', '1 other'], ['You', '2 others'], ['1 person'], ['3 people']]);
  });
});
