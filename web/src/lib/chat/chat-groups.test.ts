import { groupChat } from './chat-groups';
import type { ChatEntry } from './chat-log';

const message = (id: number, sender: string, at: number, self = false): ChatEntry =>
  ({ kind: 'message', id, sender, text: `Text ${id}`, at, self });

describe('groupChat', () => {
  it('puts what one person writes in a row under one name', () => {
    expect(groupChat([message(1, 'June', 0), message(2, 'June', 1_000), message(3, 'Mara', 2_000)])).toEqual([
      { kind: 'messages', id: 1, sender: 'June', self: false, at: 0, lines: [{ id: 1, text: 'Text 1' }, { id: 2, text: 'Text 2' }] },
      { kind: 'messages', id: 3, sender: 'Mara', self: false, at: 2_000, lines: [{ id: 3, text: 'Text 3' }] },
    ]);
  });

  it('starts again after five minutes of silence', () => {
    const minutes = 60_000;
    const lines = [message(1, 'June', 0), message(2, 'June', 4 * minutes), message(3, 'June', 9 * minutes)];
    expect(groupChat(lines).map((group) => group.id)).toEqual([1, 3]);
  });

  it('never joins you with someone of the same name, or across a line about the room', () => {
    const lines: ChatEntry[] = [
      message(1, 'June', 0, true),
      message(2, 'June', 1),
      { kind: 'system', id: 3, text: 'Sharing paused', at: 2 },
      message(4, 'June', 3),
    ];
    expect(groupChat(lines).map((group) => group.id)).toEqual([1, 2, 3, 4]);
  });
});
