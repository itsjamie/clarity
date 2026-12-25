import type { ShareSource } from '@/features/voice/share-publisher';
import { mirrorWords, runningShare, shapeOf, shareWords, type RunningShare } from './own-share-words';

const track = (settings: MediaTrackSettings = {}) => ({ getSettings: () => settings }) as MediaStreamTrack;
const source = (more: Partial<ShareSource> = {}): ShareSource => ({ track: track(), surface: 'window', label: 'window:1:0', sound: 'off', ...more });
const live = (more: Partial<Extract<RunningShare, { change: object }>> = {}): RunningShare => ({ kind: 'live', source: source(), change: { kind: 'none' }, ...more });

describe('your own shared screen', () => {
  it('has something to show from the moment there is a source until sharing ends', () => {
    const starting = { kind: 'starting', source: source() } as const;
    for (const running of [starting, live(), live({ kind: 'paused' })]) expect(runningShare(running)).toBe(running);
    for (const kind of ['idle', 'choosing', 'closed'] as const) expect(runningShare({ kind })).toBeUndefined();
    expect(runningShare({ kind: 'failed', reason: 'failed' })).toBeUndefined();
  });

  it.each<[string, RunningShare, string, string]>([
    ['starts', { kind: 'starting', source: source({ surface: 'monitor' }) }, 'Starting to share your entire screen…', 'Nobody sees it yet.'],
    ['is live with its sound', live({ source: source({ surface: 'browser', sound: 'on' }) }), 'You’re sharing a browser tab, with its sound.', 'Everyone in this call can see it.'],
    ['is live without sound', live({ source: source({ sound: 'off' }) }), 'You’re sharing a window, without sound.', 'Everyone in this call can see it.'],
    ['has no sound although it was asked for', live({ source: source({ sound: 'missing' }) }), 'You’re sharing a window, without sound.', 'Everyone in this call can see it.'],
    ['is paused', live({ kind: 'paused' }), 'Your screen is paused', 'Nobody sees it until you resume.'],
    ['gives way to another source', live({ change: { kind: 'taking', source: source({ surface: 'monitor' }) } }), 'Switching to your entire screen…',
      'Until then nothing changes for the others.'],
    ['goes on while you choose', live({ change: { kind: 'choosing' } }), 'You’re sharing a window, without sound.', 'Everyone in this call can see it.'],
    ['goes on after a change that failed', live({ change: { kind: 'refused' } }), 'You’re sharing a window, without sound.', 'Everyone in this call can see it.'],
  ])('says what happens when it %s', (_, sharing, title, text) => {
    expect(shareWords(sharing)).toEqual({ title, text });
  });

  it('says why it shows no preview of this page', () => {
    expect(mirrorWords(source({ surface: 'monitor' }))).toBe('Clarity Share is on the screen you share, so there’s no preview.');
    expect(mirrorWords(source())).toBe('This is Clarity Share itself, so there’s no preview.');
  });

  it('has the shape of what is captured, or the common one until that is known', () => {
    expect(shapeOf(track({ width: 1000, height: 2000 }))).toBe(0.5);
    expect(shapeOf(track())).toBe(16 / 9);
  });
});
