import { observePlayback } from './playback-machine';

describe('playback observations', () => {
  const sample = { frames: 1, candidatePath: 'relay' } as const;
  it('counts only after admission and once despite repeated samples or resumes', () => {
    const idle = { kind: 'idle' } as const;
    expect(observePlayback(idle, sample, 0)).toEqual([idle, []]);
    const [waiting, start] = observePlayback(idle, 'live', 100);
    expect(start).toEqual(['started']);
    expect(observePlayback(waiting, 'live', 300)).toEqual([waiting, []]);
    expect(observePlayback(waiting, { ...sample, frames: 0 }, 500)).toEqual([waiting, []]);
    const [done, events] = observePlayback(waiting, sample, 10100);
    expect(events).toEqual(['frame_3_to_10s', 'relay']);
    expect(observePlayback(done, sample, 11000)).toEqual([done, []]);
    expect(observePlayback(done, 'failed', 11000)).toEqual([done, ['failed']]);
    expect(observePlayback(done, 'interrupted', 11000)).toEqual([done, ['interrupted']]);
  });
  it('can classify a route later and ignores frames after ending', () => {
    const waiting = { kind: 'waiting', since: 0 } as const;
    const [later, events] = observePlayback(waiting, { frames: 1, candidatePath: 'determining' }, 500);
    expect(events).toEqual(['frame_under_3s']);
    expect(observePlayback(later, { ...sample, candidatePath: 'direct' }, 11000)[1]).toEqual(['direct']);
    expect(observePlayback(waiting, sample, 11000)[1]).toEqual(['frame_over_10s', 'relay']);
    const [end] = observePlayback(waiting, 'end', 10);
    expect(observePlayback(end, sample, 20)[1]).toEqual([]);
  });
});
