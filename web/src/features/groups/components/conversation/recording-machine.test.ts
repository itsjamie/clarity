import { canSend, MOST, recordingTransition as step, type Recording } from './recording-machine';

const opening: Recording = { kind: 'opening' };
const recording = step(opening, { kind: 'opened' });
const heard = step(recording, { kind: 'heard', pieces: 1, level: 9 });
const spoken = step(recording, { kind: 'heard', pieces: 5, level: 9 });

describe('a recording', () => {
  it('waits for the microphone, and has a level for every 100 ms from then on', () => {
    expect(step(opening, { kind: 'heard', pieces: 1, level: 9 })).toBe(opening);
    expect(recording).toEqual({ kind: 'recording', levels: [] });
    expect(heard).toEqual({ kind: 'recording', levels: [9] });
    expect(step(heard, { kind: 'opened' })).toBe(heard);
  });

  it('fills what a busy browser missed, and counts no piece twice', () => {
    expect(step(heard, { kind: 'heard', pieces: 4, level: 20 })).toEqual({ kind: 'recording', levels: [9, 20, 20, 20] });
    expect(step(heard, { kind: 'heard', pieces: 1, level: 20 })).toBe(heard);
  });

  it('lets the last words in after stop and after send', () => {
    const stopped = step(spoken, { kind: 'stop' });
    expect(stopped).toEqual({ kind: 'ending', levels: [9, 9, 9, 9, 9] });
    expect(step(stopped, { kind: 'heard', pieces: 6, level: 12 })).toEqual({ kind: 'ending', levels: [9, 9, 9, 9, 9, 12] });
    const sent = step(spoken, { kind: 'send', replyTo: { id: 'm', revision: 0 } });
    expect(sent).toEqual({ kind: 'ending', levels: [9, 9, 9, 9, 9], send: { replyTo: { id: 'm', revision: 0 } } });
    // Someone may press Send right after Stop, and a cut takes nothing back.
    expect(step(stopped, { kind: 'send' })).toEqual({ kind: 'ending', levels: [9, 9, 9, 9, 9], send: {} });
    expect(step(sent, { kind: 'stop', cut: 'left' })).toBe(sent);
  });

  it('is not sent within half a second, by a press that was meant for the menu', () => {
    const early = step(recording, { kind: 'heard', pieces: 4, level: 9 });
    expect(canSend(early)).toBe(false);
    expect(step(early, { kind: 'send' })).toBe(early);
    expect(canSend(spoken)).toBe(true);
  });

  it('ends by itself after ten minutes', () => {
    const almost = step(recording, { kind: 'heard', pieces: MOST - 1, level: 3 });
    expect(almost.kind).toBe('recording');
    const full = step(almost, { kind: 'heard', pieces: MOST + 7, level: 3 });
    expect(full).toMatchObject({ kind: 'ending', cut: 'full' });
    expect(full).toHaveProperty('levels.length', MOST);
    expect(step(full, { kind: 'heard', pieces: MOST + 8, level: 3 })).toBe(full);
  });

  it('says why it ended when nobody ended it', () => {
    expect(step(heard, { kind: 'stop', cut: 'lost' })).toEqual({ kind: 'ending', levels: [9], cut: 'lost' });
  });

  it('is over at once while there is nothing to keep, and never begins again', () => {
    const over = step(opening, { kind: 'stop', cut: 'left' });
    expect(over).toEqual({ kind: 'over' });
    expect(step(opening, { kind: 'send' })).toBe(opening);
    expect(step(heard, { kind: 'over' })).toEqual(over);
    for (const event of [{ kind: 'opened' }, { kind: 'heard', pieces: 1, level: 1 }, { kind: 'stop' }, { kind: 'send' }, { kind: 'over' }] as const) expect(step(over, event)).toBe(over);
  });
});
