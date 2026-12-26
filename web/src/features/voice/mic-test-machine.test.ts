import { micTestTransition as step, type MicTest } from './mic-test-machine';

const idle: MicTest = { kind: 'idle' };
const ticket = Symbol();
const start = { kind: 'start', ticket, constraints: { noiseSuppression: true } } as const;
const pending = step(idle, start);
const level = { kind: 'level', ticket, level: 30 } as const;
const measuring = step(pending, level);

describe('local microphone test', () => {
  it('captures only after explicit start and preserves its settings until stop or failure', () => {
    expect(pending.kind).toBe('requesting');
    expect(measuring).toEqual({ ...pending, kind: 'measuring', level: 30 });
    expect(step(measuring, { ...level, level: 66 })).toEqual({ ...measuring, level: 66 });
    for (const state of [pending, measuring]) {
      expect(step(state, { ...start, ticket: Symbol() })).toBe(state);
      expect(step(state, { kind: 'stop', ticket })).toEqual(idle);
      const failed = step(state, { kind: 'failed', ticket });
      expect(failed.kind).toBe('failed');
      expect(step(failed, start)).toEqual(pending);
    }
  });

  it('starts over when another microphone or other processing is chosen', () => {
    const change = { kind: 'change', ticket: Symbol(), constraints: { noiseSuppression: false } } as const;
    for (const state of [pending, measuring]) {
      expect(step(state, change)).toEqual({ ...change, kind: 'requesting' });
      // The input it had is retired.
      expect(step(step(state, change), level)).toEqual({ ...change, kind: 'requesting' });
    }
    // It never starts a test, and takes back a failure that was about another microphone.
    expect(step(idle, change)).toBe(idle);
    expect(step({ kind: 'failed' }, change)).toEqual(idle);
  });

  it('ignores late samples, expiry and device errors from retired inputs', () => {
    const next = step(idle, { ...start, ticket: Symbol() });
    for (const state of [idle, next]) {
      expect(step(state, level)).toBe(state);
      expect(step(state, { kind: 'stop', ticket })).toBe(state);
      expect(step(state, { kind: 'failed', ticket })).toBe(state);
    }
  });
});
