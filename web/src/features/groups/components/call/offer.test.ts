import type { VoiceSnapshot } from '@/features/voice/voice-engine';
import type { CallPerson } from './call-people';
import { loadOf, noteOf, offerOf } from './offer';

const person = (name: string, more: Partial<CallPerson> = {}): CallPerson =>
  ({ identity: 'id-' + name, name, local: false, muted: false, speaking: false, volume: 100, locallyMuted: false, ...more });
const screen = (name: string, watching = false) => ({ id: 'screen-' + name, identity: 'id-' + name, watching }) as VoiceSnapshot['screens'][number];
const participants = ['mara', 'dan', 'eve', 'alex', 'sam'].map(name => person(name));

const place = { kind: 'native', host: document.createElement('video') } as const;

describe('what a tile offers', () => {
  it('is nothing without a screen, or while the screen has its picture on the stage', () => {
    expect(offerOf(person('mara'), { participants, screens: [] }, undefined)).toEqual({ kind: 'none' });
    expect(offerOf(person('mara'), { participants, screens: [screen('mara', true)] }, undefined)).toEqual({ kind: 'none' });
  });

  it('is to watch, instead of another one only when there are four already', () => {
    expect(offerOf(person('mara'), { participants, screens: [screen('mara'), screen('dan', true)] }, undefined))
      .toEqual({ kind: 'watch', id: 'screen-mara', instead: [] });
    const others = ['dan', 'eve', 'alex', 'sam'];
    const offer = (count: number) => offerOf(person('mara'), {
      participants, screens: [screen('mara'), ...others.slice(0, count).map(name => screen(name, true))],
    }, undefined);
    expect(offer(3)).toEqual({ kind: 'watch', id: 'screen-mara', instead: [] });
    expect(offer(4)).toEqual({ kind: 'watch', id: 'screen-mara', instead: others.map(name => ({ id: 'screen-' + name, name })) });
  });

  it('is to bring back a screen that has its own window', () => {
    const popped = new Map([['screen-mara', place]]);
    const screens = [screen('mara', true), screen('dan', true)];
    expect(offerOf(person('mara'), { participants, screens }, popped)).toEqual({ kind: 'window', id: 'screen-mara', place });
    expect(offerOf(person('dan'), { participants, screens }, popped)).toEqual({ kind: 'none' });
  });
});

describe('the line below a name', () => {
  const none = { kind: 'none' } as const;
  it('says where the picture is, that you are alone, or that you hold a key to talk', () => {
    expect(noteOf(person('mara'), { kind: 'window', id: 's', place }, false)).toBe('In its own window');
    expect(noteOf(person('me'), none, true)).toBe('Nobody else is here.');
    expect(noteOf(person('me', { pushToTalk: true }), none, false)).toBe('Push to talk');
    expect(noteOf(person('me', { pushToTalk: true, deafened: true }), none, false)).toBeUndefined();
    expect(noteOf(person('mara'), none, false)).toBeUndefined();
  });

  it('counts towards what the tile needs room for', () => {
    expect(loadOf({}, none, undefined)).toBe('name');
    expect(loadOf({}, none, 'Push to talk')).toBe('note');
    expect(loadOf({ screen: 'live' }, none, undefined)).toBe('live');
    expect(loadOf({ screen: 'live' }, { kind: 'watch', id: 's', instead: [] }, undefined)).toBe('offer');
    expect(loadOf({ screen: 'live' }, { kind: 'window', id: 's', place }, 'In its own window')).toBe('window');
  });
});
