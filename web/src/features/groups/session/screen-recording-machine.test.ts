import { expect, it } from 'vitest';
import { holds, nothing, screenRecordingTransition as step, type Film, type ScreenRecording, type ScreenRecordingEvent } from './screen-recording-machine';

const at = { groupId: 'crew', channelId: 'general' };
const film = (nonce: string): Film => ({ nonce, file: new File(['film'], 'Screen recording.webm'), media: { kind: 'video', milliseconds: 1_000, recorded: true } });
const after = (...events: ScreenRecordingEvent[]) => events.reduce(step, nothing);

const ask = { kind: 'ask', at } as const;
const choose = { kind: 'choose', nonce: 'one' } as const;
const begun = { kind: 'begun', nonce: 'one', now: 5 } as const;
const stop = { kind: 'stop', nonce: 'one' } as const;
const finished = { kind: 'finished', film: film('one') } as const;
const ticket = Symbol();
const voice = [{ kind: 'microphone', ticket }, { kind: 'opened', ticket }] as const;

const asking = after(ask);
const choosing = after(ask, choose);
const recording = after(ask, choose, begun);
const finishing = after(ask, choose, begun, stop);
const look = after(ask, choose, begun, stop, finished);
const again = step(look, { kind: 'again' });
const every: ScreenRecording[] = [nothing, asking, choosing, recording, finishing, look];

it('goes from the question to the look at the recording', () => {
  expect(asking).toEqual({ kind: 'asking', at, microphone: { kind: 'off' } });
  expect(choosing).toEqual({ kind: 'choosing', at, microphone: { kind: 'off' }, nonce: 'one' });
  expect(recording).toEqual({ kind: 'recording', at, microphone: false, nonce: 'one', since: 5 });
  expect(finishing).toEqual({ ...recording, kind: 'finishing' });
  expect(look).toEqual({ kind: 'look', at, film: finished.film });
  expect(step(look, { kind: 'leave' })).toBe(nothing);
  // It waits in the message box then, and comes back from there.
  expect(step(nothing, { kind: 'show', at, film: finished.film })).toEqual(look);
});

it('takes each step only where it belongs', () => {
  const places: [ScreenRecordingEvent, ScreenRecording['kind'][]][] = [
    [{ kind: 'ask', at: { groupId: 'other', channelId: 'other' } }, ['none']],
    [{ kind: 'show', at, film: film('two') }, ['none']],
    [{ kind: 'microphone', ticket: Symbol() }, ['asking']],
    [{ ...choose, nonce: 'two' }, ['asking']],
    [begun, ['choosing']],
    [{ kind: 'dismissed', nonce: 'one' }, ['choosing']],
    [{ kind: 'failed', nonce: 'one', problem: 'No.' }, ['choosing', 'finishing']],
    [stop, ['recording']],
    [finished, ['finishing']],
    [{ kind: 'again' }, ['look']],
    [{ kind: 'leave' }, ['asking', 'choosing', 'look']],
    [{ kind: 'forget' }, ['asking', 'choosing', 'recording', 'finishing', 'look']],
  ];
  for (const [event, moves] of places) {
    expect([event.kind, ...every.filter(state => step(state, event) !== state).map(({ kind }) => kind)]).toEqual([event.kind, ...moves]);
  }
});

it('ignores what a former picker or recording still brings', () => {
  const events: ScreenRecordingEvent[] = [begun, stop, finished, { kind: 'dismissed', nonce: 'one' }, { kind: 'failed', nonce: 'one', problem: 'No.' }];
  const next = [asking, { ...choose, nonce: 'two' }, { ...begun, nonce: 'two' }, { ...stop, nonce: 'two' }] as const;
  const [first, ...rest] = next;
  let state: ScreenRecording = first;
  for (const event of rest) {
    state = step(state, event);
    for (const late of events) expect(step(state, late)).toBe(state);
  }
});

it('has no microphone until someone turns it on', () => {
  const opening = step(asking, voice[0]);
  expect(opening).toMatchObject({ microphone: { kind: 'opening', ticket } });
  expect(step(opening, choose)).toBe(opening);
  const on = step(opening, voice[1]);
  expect(on).toMatchObject({ microphone: { kind: 'on', ticket } });
  expect(step(on, { kind: 'microphone' })).toEqual(asking);
  expect(after(ask, ...voice, choose, begun)).toMatchObject({ kind: 'recording', microphone: true });
});

it('says why there is no microphone, also when it goes while the picker is open', () => {
  const refused = { kind: 'refused', ticket, problem: 'It is gone.' } as const;
  const told = { kind: 'asking', at, microphone: { kind: 'off' }, problem: 'It is gone.' };
  expect(after(ask, voice[0], refused)).toEqual(told);
  expect(after(ask, ...voice, refused)).toEqual(told);
  expect(after(ask, ...voice, choose, refused)).toEqual(told);
  // The next try starts without the old reason.
  expect(after(ask, voice[0], refused, voice[0])).not.toHaveProperty('problem');
  expect(after(ask, voice[0], refused, choose)).not.toHaveProperty('problem');
});

it('ignores a microphone that nobody waits for anymore', () => {
  const late = [{ kind: 'opened', ticket }, { kind: 'refused', ticket, problem: 'No.' }] as const;
  const other = Symbol();
  for (const state of [...every, after(ask, voice[0], { kind: 'microphone' }), after(ask, voice[0], { kind: 'microphone', ticket: other })]) {
    for (const event of late) expect(step(state, event)).toBe(state);
  }
});

it('keeps the microphone and says why when a screen did not come', () => {
  expect(after(ask, ...voice, choose, { kind: 'failed', nonce: 'one', problem: 'Blocked.' }))
    .toEqual({ kind: 'asking', at, microphone: { kind: 'on', ticket }, problem: 'Blocked.' });
});

it('asks again when nothing was recorded', () => {
  expect(step(finishing, { kind: 'failed', nonce: 'one', problem: 'Nothing.' })).toEqual({ ...asking, problem: 'Nothing.' });
});

it('leaves nothing when someone closes the question or the picker', () => {
  expect(step(asking, { kind: 'leave' })).toBe(nothing);
  expect(step(choosing, { kind: 'leave' })).toBe(nothing);
  expect(step(choosing, { kind: 'dismissed', nonce: 'one' })).toBe(nothing);
});

it('keeps the last recording until a new one has begun', () => {
  const picking = step(again, { ...choose, nonce: 'two' });
  for (const [state, event] of [[again, { kind: 'leave' }], [picking, { kind: 'leave' }], [picking, { kind: 'dismissed', nonce: 'two' }]] as const) {
    expect(step(state, event)).toEqual(look);
  }
  expect(step(picking, { kind: 'failed', nonce: 'two', problem: 'Blocked.' })).toEqual({ ...asking, problem: 'Blocked.', last: finished.film });
  expect(step(again, voice[0])).toMatchObject({ last: finished.film });
  expect(step(picking, { ...begun, nonce: 'two' })).toEqual({ ...recording, nonce: 'two' });
});

it('ends from everywhere, and then holds nothing', () => {
  for (const state of [...every, again]) expect(step(state, { kind: 'forget' })).toBe(nothing);
  expect(holds(nothing)).toEqual({ screen: false, microphone: false });
});

it('has the screen and the microphone open only while they are wanted', () => {
  const place = { at, nonce: 'one' };
  expect(holds(asking)).toEqual({ screen: false, microphone: false });
  expect(holds(after(ask, voice[0]))).toEqual({ screen: false, microphone: true });
  expect(holds(after(ask, ...voice, choose))).toEqual({ screen: false, microphone: true });
  expect(holds(after(ask, ...voice, choose, begun))).toEqual({ screen: true, microphone: true, place });
  expect(holds(after(ask, ...voice, choose, begun, stop))).toEqual({ screen: false, microphone: false, place });
  expect(holds(recording)).toEqual({ screen: true, microphone: false, place });
  expect(holds(look)).toEqual({ screen: false, microphone: false, place });
  expect(holds(again)).toEqual({ screen: false, microphone: false, place });
});
