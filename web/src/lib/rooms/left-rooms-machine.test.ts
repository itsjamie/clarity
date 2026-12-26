import { leftRoomsTransition, type KnownRoom, type LeftRoomsEvent } from './left-rooms-machine';

const running = (id: string, page: string, closesAt = 900): KnownRoom => ({ kind: 'running', id, page, closesAt });
const left = (id: string, closesAt = 60): KnownRoom => ({ kind: 'left', id, closesAt });
const after = (rooms: readonly KnownRoom[], event: LeftRoomsEvent, now = 0) => leftRoomsTransition(rooms, event, now);

describe('left rooms machine', () => {
  it('knows which page runs a room: the last one that was let in', () => {
    const event = { type: 'ENTERED', id: 'one', page: 'b', closesAt: 900 } as const;
    for (const before of [[], [left('one')], [running('one', 'a')], [running('one', 'b', 800)]]) {
      expect(after([left('two'), ...before], event)).toEqual([left('two'), running('one', 'b')]);
    }
  });

  it('lists a room when the page that runs it goes away', () => {
    expect(after([running('one', 'a'), running('two', 'a')], { type: 'LEFT', id: 'one', page: 'a', closesAt: 60 }))
      .toEqual([left('one'), running('two', 'a')]);
  });

  it.each([
    ['another one was let in after it', running('one', 'b')],
    ['nobody runs the room, and its time already goes by', left('one')],
  ])('changes nothing when a page goes away while %s', (_, room) => {
    expect(after([room], { type: 'LEFT', id: 'one', page: 'a', closesAt: 90 })).toEqual([room]);
    expect(after([], { type: 'LEFT', id: 'one', page: 'a', closesAt: 90 })).toEqual([]);
  });

  it('forgets a room that is over, and no other', () => {
    expect(after([left('one'), left('two')], { type: 'OVER', id: 'one' })).toEqual([left('two')]);
    expect(after([running('one', 'a'), left('two')], { type: 'OVER', id: 'one' })).toEqual([left('two')]);
  });

  it.each<[string, LeftRoomsEvent]>([
    ['enters', { type: 'ENTERED', id: 'three', page: 'a', closesAt: 5 }],
    ['leaves', { type: 'LEFT', id: 'three', page: 'a', closesAt: 5 }],
    ['ends', { type: 'OVER', id: 'three' }],
  ])('forgets each room when its time is over, whenever somebody %s another one', (_, event) => {
    const rooms = [left('one', 60), running('two', 'a', 90)];
    expect(after(rooms, event, 59)).toEqual(rooms);
    expect(after(rooms, event, 60)).toEqual([running('two', 'a', 90)]);
    expect(after(rooms, event, 90)).toEqual([]);
  });

  it('lists no room that is already closed', () => {
    expect(after([running('one', 'a')], { type: 'LEFT', id: 'one', page: 'a', closesAt: 60 }, 60)).toEqual([]);
  });
});
