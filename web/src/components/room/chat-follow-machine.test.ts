import { ChatLog } from '@/lib/chat/chat-log';
import { chatFollowTransition, FOLLOWING, newsBelow } from './chat-follow-machine';

const away = (latest: number) => ({ kind: 'scrolled', atEnd: false, latest }) as const;

describe('chat follow', () => {
  it('stays where the reader scrolled to, and counts what came in since', () => {
    const log = new ChatLog();
    log.addMessage('June', 'One');
    const reading = chatFollowTransition(FOLLOWING, away(1));
    expect(reading).toEqual({ kind: 'reading', seen: 1 });
    expect(newsBelow(reading, log.getSnapshot().entries)).toBe(0);
    log.addSystem('Sharing started');
    log.addMessage('June', 'Two');
    expect(newsBelow(reading, log.getSnapshot().entries)).toBe(1);
    expect(chatFollowTransition(reading, away(3))).toBe(reading);
  });

  it('follows again at the end, and after sending', () => {
    const reading = chatFollowTransition(FOLLOWING, away(4));
    expect(chatFollowTransition(reading, { kind: 'scrolled', atEnd: true, latest: 5 })).toEqual(FOLLOWING);
    expect(chatFollowTransition(reading, { kind: 'sent' })).toEqual(FOLLOWING);
    expect(newsBelow(FOLLOWING, [])).toBe(0);
    expect(chatFollowTransition(FOLLOWING, { kind: 'sent' })).toBe(FOLLOWING);
  });
});
