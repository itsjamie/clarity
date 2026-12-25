import { stageBarTransition, type StageBar } from './stage-bar-machine';

const shown: StageBar = { kind: 'shown', since: 1_000 };

describe('stage bar', () => {
  it('hides when its time is up, unless it is in use', () => {
    expect(stageBarTransition(shown, { kind: 'due', since: 1_000, inUse: false, now: 4_000 })).toEqual({ kind: 'hidden' });
    expect(stageBarTransition(shown, { kind: 'due', since: 1_000, inUse: true, now: 4_000 }))
      .toEqual({ kind: 'shown', since: 4_000 });
  });

  it('starts the time again when something moves, and comes back when hidden', () => {
    expect(stageBarTransition(shown, { kind: 'activity', now: 2_000 })).toEqual({ kind: 'shown', since: 2_000 });
    expect(stageBarTransition({ kind: 'hidden' }, { kind: 'activity', now: 2_000 })).toEqual({ kind: 'shown', since: 2_000 });
  });

  it('counts moves that follow at once as one', () => {
    expect(stageBarTransition(shown, { kind: 'activity', now: 1_399 })).toBe(shown);
  });

  it('ignores a timer from before the last move', () => {
    const later = stageBarTransition(shown, { kind: 'activity', now: 2_000 });
    expect(stageBarTransition(later, { kind: 'due', since: 1_000, inUse: false, now: 4_000 })).toBe(later);
    const hidden: StageBar = { kind: 'hidden' };
    expect(stageBarTransition(hidden, { kind: 'due', since: 1_000, inUse: false, now: 4_000 })).toBe(hidden);
  });

  it('comes and goes with a tap on the picture', () => {
    const hidden = stageBarTransition(shown, { kind: 'tap', now: 1_100 });
    expect(hidden).toEqual({ kind: 'hidden' });
    expect(stageBarTransition(hidden, { kind: 'tap', now: 1_200 })).toEqual({ kind: 'shown', since: 1_200 });
  });
});
