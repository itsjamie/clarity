import type { ShareSnapshot } from '@/features/voice/share-publisher';
import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import { callPeople } from './call-people';

const person = (identity: string, change = {}) =>
  ({ identity, name: 'clr-' + identity, local: identity === 'me', speaking: false, muted: false, volume: 100, locallyMuted: false, ...change });
const screen = (identity: string, paused: boolean) =>
  ({ id: 'screen-' + identity, identity, paused, watching: false, hasAudio: false, volume: 100, quality: { kind: 'auto' } }) as unknown as VoiceSnapshot['screens'][number];
const source = { track: {} as MediaStreamTrack, label: 'screen:0:0', sound: 'off' } as const;
const none = { kind: 'none' } as const;

const people = (change: Partial<Parameters<typeof callPeople>[0]>) => callPeople({
  participants: [person('me'), person('a'), person('b')], screens: [], sharing: { kind: 'idle' }, deafened: false, pushToTalk: false, ...change,
});

describe('people in a call', () => {
  it('says who shares a screen, and whether it is paused', () => {
    expect(people({ screens: [screen('a', false), screen('b', true)] }).map(item => item.screen)).toEqual([undefined, 'live', 'paused']);
  });

  it.each<[ShareSnapshot, string | undefined]>([
    [{ kind: 'idle' }, undefined], [{ kind: 'choosing' }, undefined], [{ kind: 'closed' }, undefined],
    [{ kind: 'failed', reason: 'failed' }, undefined], [{ kind: 'starting', source }, undefined],
    [{ kind: 'live', source, change: none }, 'live'], [{ kind: 'live', source, change: { kind: 'taking', source } }, 'live'],
    [{ kind: 'paused', source, change: none }, 'paused'],
  ])('knows your own shared screen (%o)', (sharing, expected) => {
    expect(people({ sharing })[0]!.screen).toBe(expected);
  });

  it('knows only of you that you hear nobody, or hold a key to talk', () => {
    expect(people({ deafened: true, pushToTalk: true })).toEqual([person('me', { deafened: true, pushToTalk: true }), person('a'), person('b')]);
  });
});
