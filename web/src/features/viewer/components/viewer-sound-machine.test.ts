import { savedSound, viewerSoundTransition, type ViewerSound } from './viewer-sound-machine';

const ON: ViewerSound = { kind: 'on', volume: 80 };

describe('viewer sound', () => {
  it('starts as it was saved', () => {
    expect(savedSound({ viewerMuted: false, viewerVolume: 70 })).toEqual({ kind: 'on', volume: 70 });
    expect(savedSound({ viewerMuted: true, viewerVolume: 70 })).toEqual({ kind: 'muted', volume: 70 });
    // Older versions could save a volume of nothing without muting.
    expect(savedSound({ viewerMuted: false, viewerVolume: 0 })).toEqual({ kind: 'muted', volume: 50 });
  });

  it('mutes, and comes back at the volume it had', () => {
    const muted = viewerSoundTransition(ON, { kind: 'toggle' });
    expect(muted).toEqual({ kind: 'muted', volume: 80 });
    expect(viewerSoundTransition(muted, { kind: 'toggle' })).toEqual(ON);
  });

  it('is muted at no volume, and turns back on loud enough to hear', () => {
    const slid = [60, 20, 1, 0].reduce<ViewerSound>(
      (sound, volume) => viewerSoundTransition(sound, { kind: 'volume', volume }), ON,
    );
    expect(slid).toEqual({ kind: 'muted', volume: 1 });
    expect(viewerSoundTransition(slid, { kind: 'toggle' })).toEqual({ kind: 'on', volume: 50 });
  });

  it('turns on when the volume is raised', () => {
    expect(viewerSoundTransition({ kind: 'muted', volume: 80 }, { kind: 'volume', volume: 30 }))
      .toEqual({ kind: 'on', volume: 30 });
  });

  it('waits for a press when the browser blocks sound, and leaves a chosen mute alone', () => {
    const blocked = viewerSoundTransition(ON, { kind: 'blocked' });
    expect(blocked).toEqual({ kind: 'blocked', volume: 80 });
    expect(viewerSoundTransition(blocked, { kind: 'toggle' })).toEqual(ON);
    expect(viewerSoundTransition(blocked, { kind: 'volume', volume: 30 })).toEqual({ kind: 'on', volume: 30 });
    const muted: ViewerSound = { kind: 'muted', volume: 80 };
    expect(viewerSoundTransition(muted, { kind: 'blocked' })).toBe(muted);
  });
});
