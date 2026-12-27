import { describe, expect, it } from 'vitest';
import { afterLoss, audience, notSharing, transition, wants, type ShareEvent, type ShareState } from './share-publisher-machine';

describe('screen demand', () => {
  const idle = { kind: 'unwatched' } as const;
  const waiting = { kind: 'waiting', id: 'screen' } as const;
  const watching = { kind: 'watching', id: 'screen' } as const;
  const joined = { kind: 'joined' } as const;
  const clear = { kind: 'clear' } as const;
  const update = (enabled: boolean) => ({
    trackSid: 'screen', subscribedCodecs: [{ qualities: [{ enabled: false }] }, { qualities: [{ enabled }] }],
    subscribedQualities: [{ enabled: false }],
  });
  const quality = (enabled: boolean, occupied = true) => ({ kind: 'quality', update: update(enabled), occupied } as const);

  it('opens for any subscribed layer and stops on the last layer or an empty room', () => {
    expect(audience(idle, 'screen', quality(false))).toEqual(idle);
    expect(audience(idle, 'screen', quality(true))).toEqual(watching);
    expect(audience(watching, 'screen', quality(false))).toEqual(idle);
    expect(audience(watching, 'screen', clear)).toEqual(idle);
    expect(audience(watching, 'screen', joined)).toBe(watching);
  });

  it('keeps Watch before the first roster update without sending until a viewer arrives', () => {
    expect(audience(idle, 'screen', joined)).toBe(idle);
    expect(audience(idle, 'screen', quality(true, false))).toEqual(waiting);
    expect(audience(waiting, 'screen', joined)).toEqual(watching);
    expect(audience(waiting, 'screen', quality(true))).toEqual(watching);
    expect(audience(waiting, undefined, joined)).toEqual(watching);
  });

  it('cancels an early Watch on Stop, withdrawal or replacement before the roster arrives', () => {
    for (const cancel of [quality(false, false), clear]) {
      const stopped = audience(waiting, 'screen', cancel);
      expect(stopped).toEqual(idle);
      expect(audience(stopped, 'screen', joined)).toEqual(idle);
    }
    expect(audience(waiting, 'another', joined)).toEqual(idle);
  });

  it('remembers early legacy feedback and ignores stale and audio SIDs', () => {
    const old = { ...update(false), subscribedCodecs: [], subscribedQualities: [{ enabled: true }] };
    expect(audience(idle, undefined, { ...quality(false), update: old })).toEqual(watching);
    expect(audience(idle, 'another', quality(true))).toBe(idle);
    const sound = { ...quality(false), update: { ...update(false), trackSid: 'audio' } };
    expect(audience(watching, 'screen', sound)).toBe(watching);
    expect(audience(waiting, 'screen', sound)).toBe(waiting);
  });
});

describe('share publisher machine', () => {
  const ticket = Symbol();
  const next = Symbol();
  const steps = (state: ShareState, ...events: ShareEvent[]) => events.reduce(transition, state);
  const idle: ShareState = { kind: 'idle' };
  const choosing = steps(idle, { kind: 'start', ticket });
  const starting = steps(choosing, { kind: 'selected', ticket });
  const live = steps(starting, { kind: 'published', ticket });
  const paused = steps(live, { kind: 'pause' });
  const change = (state: ShareState) => steps(state, { kind: 'start', ticket: next });
  const taking = (state: ShareState) => steps(change(state), { kind: 'selected', ticket: next });
  const late = [
    { kind: 'cancelled', ticket }, { kind: 'selected', ticket }, { kind: 'published', ticket },
    { kind: 'ended', ticket }, { kind: 'failed', ticket, reason: 'failed' },
  ] as const;

  it('publishes a chosen source once and pauses it until resumed', () => {
    expect(choosing).toEqual({ kind: 'choosing', ticket, before: idle });
    expect(steps(choosing, { kind: 'start', ticket: next })).toBe(choosing);
    expect(starting).toEqual({ kind: 'starting', ticket });
    expect(steps(starting, { kind: 'start', ticket: next })).toBe(starting);
    expect(live).toEqual({ kind: 'live', ticket, change: { kind: 'none' } });
    expect(paused).toEqual({ ...live, kind: 'paused' });
    expect(steps(paused, { kind: 'pause' })).toBe(paused);
    expect(steps(live, { kind: 'resume' })).toBe(live);
    expect(steps(paused, { kind: 'resume' })).toEqual(live);
    for (const state of [idle, choosing, starting]) {
      expect(steps(state, { kind: 'pause' }, { kind: 'resume' })).toBe(state);
    }
  });

  it('says nothing about a cancelled picker', () => {
    const closed: ShareState = { kind: 'closed' };
    const lost: ShareState = { kind: 'lost' };
    const failed: ShareState = { kind: 'failed', reason: 'blocked' };
    for (const before of [idle, closed, lost, failed]) {
      expect(steps(before, { kind: 'start', ticket }, { kind: 'cancelled', ticket })).toBe(before);
    }
    for (const state of [live, paused]) expect(steps(change(state), { kind: 'cancelled', ticket: next })).toEqual(state);
  });

  it('keeps sharing while another source is chosen, and shows the new one even if it was paused', () => {
    for (const state of [live, paused]) {
      expect(change(state)).toEqual({ ...state, change: { kind: 'choosing', next } });
      expect(change(change(state))).toEqual(change(state));
      expect(steps(change(state), { kind: 'selected', ticket })).toEqual(change(state));
      expect(taking(state)).toEqual({ ...state, change: { kind: 'taking', next, then: 'live' } });
      expect(change(taking(state))).toEqual(taking(state));
      const changed = steps(taking(state), { kind: 'published', ticket: next });
      expect(changed).toEqual({ kind: 'live', ticket: next, change: { kind: 'none' } });
      for (const event of late) expect(steps(changed, event)).toBe(changed);
    }
  });

  it('pauses and resumes at once while a source is chosen or taken over', () => {
    expect(steps(change(live), { kind: 'pause' })).toEqual(change(paused));
    expect(steps(change(paused), { kind: 'resume' })).toEqual(change(live));
    const hidden = steps(taking(live), { kind: 'pause' });
    expect(hidden).toMatchObject({ kind: 'paused', ticket, change: { then: 'paused' } });
    expect(steps(hidden, { kind: 'pause' })).toBe(hidden);
    expect(steps(hidden, { kind: 'published', ticket: next })).toMatchObject({ kind: 'paused', ticket: next });
    // The old source stays hidden for the moment until the new one is there.
    const wanted = steps(hidden, { kind: 'resume' });
    expect(wanted).toMatchObject({ kind: 'paused', ticket, change: { then: 'live' } });
    expect(steps(wanted, { kind: 'resume' })).toBe(wanted);
    expect(steps(wanted, { kind: 'published', ticket: next })).toMatchObject({ kind: 'live', ticket: next });
  });

  it('goes on with the old source when the new one fails, and says so until something else happens', () => {
    for (const state of [live, paused]) {
      const refused = { ...state, change: { kind: 'refused' } };
      expect(steps(change(state), { kind: 'failed', ticket: next, reason: 'failed' })).toEqual(refused);
      for (const event of [{ kind: 'failed', ticket: next, reason: 'failed' }, { kind: 'ended', ticket: next }] as const) {
        const kept = steps(taking(state), event);
        expect(kept).toEqual(refused);
        expect(steps(kept, { kind: 'published', ticket: next })).toBe(kept);
        expect(change(kept)).toEqual(change(state));
        expect(steps(kept, { kind: 'pause' }, { kind: 'resume' })).toEqual(live);
        expect(steps(kept, { kind: 'dismiss' })).toEqual(state);
      }
    }
  });

  it('keeps the open picker when the source closes meanwhile', () => {
    const state = steps(change(live), { kind: 'ended', ticket });
    expect(state).toEqual({ kind: 'choosing', ticket: next, before: { kind: 'closed' } });
    expect(steps(state, { kind: 'cancelled', ticket: next })).toEqual({ kind: 'closed' });
    expect(steps(state, { kind: 'selected', ticket: next }, { kind: 'published', ticket: next })).toMatchObject({ kind: 'live', ticket: next });
  });

  it('starts a new share when the old source closes while the new one takes over', () => {
    const state = steps(taking(paused), { kind: 'ended', ticket });
    expect(state).toEqual({ kind: 'starting', ticket: next });
    expect(steps(state, { kind: 'published', ticket: next })).toMatchObject({ kind: 'live', ticket: next });
  });

  it('says that the source closed until the next start or stop', () => {
    for (const state of [starting, live, paused]) {
      const closed = steps(state, { kind: 'ended', ticket });
      expect(closed).toEqual({ kind: 'closed' });
      for (const event of late) expect(steps(closed, event)).toBe(closed);
      expect(steps(closed, { kind: 'pause' })).toBe(closed);
      expect(steps(closed, { kind: 'start', ticket: next })).toEqual({ kind: 'choosing', ticket: next, before: closed });
      expect(steps(closed, { kind: 'stop' })).toEqual(idle);
    }
    const kinds = ['idle', 'closed', 'lost', 'failed', 'choosing', 'starting', 'live', 'paused'] as const;
    expect(kinds.filter(notSharing)).toEqual(['idle', 'closed', 'lost', 'failed']);
  });

  it('says that a lost connection ended it, until that was read, however often that happens', () => {
    const lost: ShareState = { kind: 'lost' };
    for (const state of [starting, live, paused, change(live), taking(live), taking(paused), lost]) expect(afterLoss(state)).toEqual(lost);
    // Nobody saw anything of these.
    for (const state of [idle, choosing, steps(live, { kind: 'dispose' })]) expect(afterLoss(state)).toEqual(idle);
    const closed: ShareState = { kind: 'closed' };
    for (const state of [closed, { kind: 'failed', reason: 'blocked' }] as const) {
      expect(afterLoss(state)).toBe(state);
      expect(afterLoss(change(state))).toBe(state);
    }
    for (const event of late) expect(steps(lost, event)).toBe(lost);
    expect(change(lost)).toEqual({ kind: 'choosing', ticket: next, before: lost });
    expect(steps(lost, { kind: 'stop' })).toEqual(idle);
  });

  it('allows retries after failure and stop, but never disposal', () => {
    for (const state of [choosing, starting, live, paused]) {
      const failed = steps(state, { kind: 'failed', ticket, reason: 'blocked' });
      expect(failed).toEqual({ kind: 'failed', reason: 'blocked' });
      expect(steps(failed, { kind: 'start', ticket: next })).toMatchObject({ kind: 'choosing', ticket: next });
      expect(steps(failed, { kind: 'stop' })).toEqual(idle);
    }
    for (const state of [choosing, starting, live, paused, change(live), taking(live)]) {
      expect(steps(state, { kind: 'stop' })).toEqual(idle);
      for (const event of late) expect(steps(state, { kind: 'stop' }, event)).toEqual(idle);
      const disposed = steps(state, { kind: 'dispose' });
      expect(disposed).toEqual({ kind: 'disposed' });
      expect(steps(disposed, { kind: 'start', ticket: next })).toBe(disposed);
      expect(steps(disposed, { kind: 'stop' })).toBe(disposed);
    }
    expect(steps(idle, { kind: 'stop' })).toBe(idle);
  });

  it('puts away what it said without touching what runs', () => {
    for (const before of [{ kind: 'closed' }, { kind: 'lost' }, { kind: 'failed', reason: 'failed' }] as const) {
      expect(steps(before, { kind: 'dismiss' })).toEqual(idle);
    }
    for (const state of [idle, choosing, starting, live, paused, change(live), taking(live)]) {
      expect(steps(state, { kind: 'dismiss' })).toBe(state);
    }
  });

  it('keeps capture only for the source on the air and the one that takes over', () => {
    const kept = (state: ShareState) => [ticket, next].filter(item => wants(state, item));
    for (const state of [idle, choosing, change(choosing)]) expect(kept(state)).toEqual([]);
    for (const state of [starting, live, paused, change(live)]) expect(kept(state)).toEqual([ticket]);
    expect(kept(taking(paused))).toEqual([ticket, next]);
    expect(kept(steps(taking(live), { kind: 'published', ticket: next }))).toEqual([next]);
  });
});
