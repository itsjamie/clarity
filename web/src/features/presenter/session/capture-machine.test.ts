import type { SharingState } from '@/generated/protocol';
import type { CaptureSettings } from '../media/screen-capture-manager';
import {
  captureOperation,
  impliedSharingState,
  initialCaptureState,
  transition,
  type Capture,
  type CaptureEvent,
  type PresenterCaptureState,
} from './capture-machine';

const settings: CaptureSettings = {
  contentHint: 'text', hasAudio: false, width: 2560, height: 1440, requested: { mode: 'text', resolution: '1440p' },
};
const stream = { id: 'first' } as unknown as MediaStream;
const replacement = { id: 'second' } as unknown as MediaStream;

describe('capture machine', () => {
  it('starts from idle and goes live when the source is picked', () => {
    const acquiring = step(initialCaptureState, { type: 'START', op: 1 });
    expect(acquiring.state.capture).toEqual({ kind: 'acquiring', op: 1, from: { kind: 'idle' } });
    expect(acquiring.send).toBeNull();

    const live = step(acquiring.state, { type: 'PICKED', op: 1, stream, settings });
    expect(live.state.capture).toEqual({ kind: 'live', stream, settings, sourceChange: null });
    expect(live.send).toBe('live');
    expect(live.state.sharing).toEqual({ confirmed: 'idle', desired: 'live' });
  });

  it('returns to where it started when acquisition fails', () => {
    const fromIdle = run(initialCaptureState, { type: 'START', op: 1 }, { type: 'FAILED', op: 1 });
    expect(fromIdle.capture).toEqual({ kind: 'idle' });

    const fromPaused = run(
      { capture: { kind: 'paused', by: 'source' }, sharing: { confirmed: 'paused', desired: null } },
      { type: 'START', op: 2 },
      { type: 'FAILED', op: 2 },
    );
    expect(fromPaused.capture).toEqual({ kind: 'paused', by: 'source' });
    expect(fromPaused.sharing).toEqual({ confirmed: 'paused', desired: null });
  });

  it('goes on without sound when that of its source ends, and ignores an earlier source', () => {
    const live = run(initialCaptureState,
      { type: 'START', op: 1 }, { type: 'PICKED', op: 1, stream, settings: { ...settings, hasAudio: true } });
    const silent = step(live, { type: 'SOUND_ENDED', stream });
    expect(silent.state.capture).toEqual({ kind: 'live', stream, settings, sourceChange: null });
    expect(silent.send).toBeNull();
    expect(step(silent.state, { type: 'SOUND_ENDED', stream }).state).toBe(silent.state);
    expect(step(live, { type: 'SOUND_ENDED', stream: replacement }).state).toBe(live);
    expect(step(initialCaptureState, { type: 'SOUND_ENDED', stream }).state).toBe(initialCaptureState);
  });

  it('ignores the continuation of a superseded operation', () => {
    const acquiring = run(initialCaptureState, { type: 'START', op: 1 });
    const released = run(acquiring, { type: 'RELEASED' });

    expect(step(released, { type: 'PICKED', op: 1, stream, settings }).state).toBe(released);
    expect(step(acquiring, { type: 'PICKED', op: 9, stream, settings }).state).toBe(acquiring);
  });

  it('accepts one operation at a time', () => {
    const acquiring = run(initialCaptureState, { type: 'START', op: 1 });
    expect(step(acquiring, { type: 'START', op: 2 }).state).toBe(acquiring);
    expect(step(acquiring, { type: 'PAUSE', op: 2 }).state).toBe(acquiring);
    expect(step(acquiring, { type: 'STOP', op: 2 }).state).toBe(acquiring);

    const live = liveState();
    expect(step(live, { type: 'START', op: 2 }).state).toBe(live);

    const suspending = run(live, { type: 'PAUSE', op: 2 });
    expect(step(suspending, { type: 'STOP', op: 3 }).state).toBe(suspending);
    expect(step(suspending, { type: 'START', op: 3 }).state).toBe(suspending);
  });

  it('pauses through suspending and tells the server first', () => {
    const suspending = step(liveState(), { type: 'PAUSE', op: 2 });
    expect(suspending.state.capture).toEqual({ kind: 'suspending', op: 2, target: { kind: 'paused', by: 'you' } });
    expect(suspending.send).toBe('paused');

    const paused = step(suspending.state, { type: 'SUSPENDED', op: 2 });
    expect(paused.state.capture).toEqual({ kind: 'paused', by: 'you' });
    expect(paused.send).toBeNull();
  });

  it('stops a live share through suspending', () => {
    const suspending = step(liveState(), { type: 'STOP', op: 2 });
    expect(suspending.state.capture).toEqual({ kind: 'suspending', op: 2, target: { kind: 'idle' } });
    expect(suspending.send).toBe('idle');
    expect(run(suspending.state, { type: 'SUSPENDED', op: 2 }).capture).toEqual({ kind: 'idle' });
  });

  it('treats the browser ending the capture as a pause, and remembers it was not yours', () => {
    const ended = step(liveState(), { type: 'TRACK_ENDED', op: 2 });
    expect(ended.state.capture).toEqual({ kind: 'suspending', op: 2, target: { kind: 'paused', by: 'source' } });
    expect(ended.send).toBe('paused');
    expect(run(ended.state, { type: 'SUSPENDED', op: 2 }).capture).toEqual({ kind: 'paused', by: 'source' });
  });

  it('stops a paused share without a capture to release', () => {
    const paused: PresenterCaptureState = {
      capture: { kind: 'paused', by: 'you' },
      sharing: { confirmed: 'paused', desired: null },
    };
    const stopped = step(paused, { type: 'STOP', op: 4 });
    expect(stopped.state.capture).toEqual({ kind: 'idle' });
    expect(stopped.send).toBe('idle');
  });

  it('changes the source within live, one change at a time', () => {
    const changing = run(liveState(), { type: 'CHANGE_SOURCE', op: 2 });
    expect(changing.capture).toMatchObject({ kind: 'live', stream, sourceChange: 2 });
    expect(step(changing, { type: 'CHANGE_SOURCE', op: 3 }).state).toBe(changing);

    const changed = step(changing, { type: 'SOURCE_CHANGED', op: 2, stream: replacement, settings });
    expect(changed.state.capture).toMatchObject({ kind: 'live', stream: replacement, sourceChange: null });
    expect(changed.send).toBeNull();

    const failed = run(changing, { type: 'SOURCE_CHANGE_FAILED', op: 2 });
    expect(failed.capture).toMatchObject({ kind: 'live', stream, sourceChange: null });
  });

  it('lets a pause supersede a source change', () => {
    const suspended = run(
      liveState(),
      { type: 'CHANGE_SOURCE', op: 2 },
      { type: 'PAUSE', op: 3 },
    );
    expect(captureOperation(suspended.capture)).toBe(3);
    expect(step(suspended, { type: 'SOURCE_CHANGED', op: 2, stream: replacement, settings }).state)
      .toBe(suspended);
  });

  it('releases any capture to idle and ends for good', () => {
    const released = step(liveState(), { type: 'RELEASED' });
    expect(released.state.capture).toEqual({ kind: 'idle' });
    expect(released.send).toBe('idle');

    const ended = step(liveState(), { type: 'ROOM_ENDED', reason: 'closed' });
    expect(ended.state.capture).toEqual({ kind: 'ended', reason: 'closed' });
    expect(ended.state.sharing.desired).toBeNull();
    expect(ended.send).toBeNull();
    for (const event of [
      { type: 'START', op: 9 },
      { type: 'RELEASED' },
      { type: 'AUTH_SUCCEEDED', sharingState: 'live' },
      { type: 'SERVER_STATE', sharingState: 'paused' },
      // The server may still say that its time ran out.
      { type: 'ROOM_ENDED', reason: 'expired' },
    ] satisfies CaptureEvent[]) {
      const next = step(ended.state, event);
      expect(next.state.capture).toEqual({ kind: 'ended', reason: 'closed' });
      expect(next.send).toBeNull();
    }
  });

  it('implies the sharing state each capture should have on the server', () => {
    const cases: [Capture, SharingState][] = [
      [{ kind: 'idle' }, 'idle'],
      [{ kind: 'acquiring', op: 1, from: { kind: 'idle' } }, 'idle'],
      [{ kind: 'acquiring', op: 1, from: { kind: 'paused', by: 'you' } }, 'paused'],
      [{ kind: 'live', stream, settings, sourceChange: null }, 'live'],
      [{ kind: 'suspending', op: 1, target: { kind: 'paused', by: 'you' } }, 'paused'],
      [{ kind: 'suspending', op: 1, target: { kind: 'idle' } }, 'idle'],
      [{ kind: 'paused', by: 'source' }, 'paused'],
      [{ kind: 'ended', reason: 'expired' }, 'idle'],
    ];
    for (const [capture, sharingState] of cases) {
      expect(impliedSharingState(capture)).toBe(sharingState);
    }
  });
});

describe('sharing sync', () => {
  it('is in sync once the server confirms the desired state', () => {
    const live = liveState();
    const confirmed = step(live, { type: 'SERVER_STATE', sharingState: 'live' });
    expect(confirmed.state.sharing).toEqual({ confirmed: 'live', desired: null });
    expect(confirmed.send).toBeNull();
  });

  it('keeps a newer desired state when an earlier update echoes', () => {
    const resumedBeforeEcho = run(
      confirmedLive(),
      { type: 'PAUSE', op: 2 },
      { type: 'SUSPENDED', op: 2 },
      { type: 'START', op: 3 },
      { type: 'PICKED', op: 3, stream: replacement, settings },
    );
    // The resume is sent again although the server last confirmed live, since
    // the pause still in flight would otherwise land after it.
    expect(resumedBeforeEcho.sharing).toEqual({ confirmed: 'live', desired: 'live' });

    const pauseEcho = step(resumedBeforeEcho, { type: 'SERVER_STATE', sharingState: 'paused' });
    expect(pauseEcho.state.sharing).toEqual({ confirmed: 'paused', desired: 'live' });
    expect(pauseEcho.send).toBeNull();

    const liveEcho = run(pauseEcho.state, { type: 'SERVER_STATE', sharingState: 'live' });
    expect(liveEcho.sharing).toEqual({ confirmed: 'live', desired: null });
  });

  it('corrects the server when it changes the state while in sync', () => {
    const reset = step(confirmedLive(), { type: 'SERVER_STATE', sharingState: 'idle' });
    expect(reset.state.sharing).toEqual({ confirmed: 'idle', desired: 'live' });
    expect(reset.send).toBe('live');
  });

  it('re-announces the local state on every authentication, even when the snapshot agrees', () => {
    const authenticated = step(confirmedLive(), { type: 'AUTH_SUCCEEDED', sharingState: 'live' });
    expect(authenticated.state.sharing).toEqual({ confirmed: 'live', desired: 'live' });
    expect(authenticated.send).toBe('live');

    const idle = step(initialCaptureState, { type: 'AUTH_SUCCEEDED', sharingState: 'idle' });
    expect(idle.send).toBe('idle');
    expect(run(idle.state, { type: 'SERVER_STATE', sharingState: 'idle' }).sharing)
      .toEqual({ confirmed: 'idle', desired: null });
  });

  it('keeps a live capture live when a fresh authentication reset the room to idle', () => {
    const authenticated = step(confirmedLive(), { type: 'AUTH_SUCCEEDED', sharingState: 'idle' });
    expect(authenticated.state.capture.kind).toBe('live');
    expect(authenticated.send).toBe('live');
  });

  it('keeps a live capture live when the fresh-authentication reset arrives after the snapshot', () => {
    const authenticated = run(confirmedLive(), { type: 'AUTH_SUCCEEDED', sharingState: 'live' });
    const reset = step(authenticated, { type: 'SERVER_STATE', sharingState: 'idle' });
    expect(reset.state.sharing).toEqual({ confirmed: 'idle', desired: 'live' });
    expect(reset.send).toBeNull();

    const echoed = run(reset.state, { type: 'SERVER_STATE', sharingState: 'live' });
    expect(echoed.sharing).toEqual({ confirmed: 'live', desired: null });
    expect(echoed.capture.kind).toBe('live');
  });

  it('completes a stop locally and syncs it on the next authentication', () => {
    // The update sent on STOP fails while signaling is down; nothing about the
    // capture waits for it.
    const stopped = run(confirmedLive(), { type: 'STOP', op: 2 }, { type: 'SUSPENDED', op: 2 });
    expect(stopped.capture).toEqual({ kind: 'idle' });
    expect(stopped.sharing).toEqual({ confirmed: 'live', desired: 'idle' });

    const authenticated = step(stopped, { type: 'AUTH_SUCCEEDED', sharingState: 'live' });
    expect(authenticated.send).toBe('idle');
    expect(authenticated.state.sharing).toEqual({ confirmed: 'live', desired: 'idle' });
  });

  it.each(['live', 'paused'] as const)(
    'resets a %s room that a reloaded presenter has no capture for',
    (sharingState) => {
      const authenticated = step(initialCaptureState, { type: 'AUTH_SUCCEEDED', sharingState });
      expect(authenticated.state.capture).toEqual({ kind: 'idle' });
      expect(authenticated.state.sharing).toEqual({ confirmed: sharingState, desired: 'idle' });
      expect(authenticated.send).toBe('idle');
    },
  );

  it('never marks the capture paused from the server echo', () => {
    const suspending = run(confirmedLive(), { type: 'PAUSE', op: 2 });
    const echoed = step(suspending, { type: 'SERVER_STATE', sharingState: 'paused' });

    expect(echoed.state.capture).toEqual({ kind: 'suspending', op: 2, target: { kind: 'paused', by: 'you' } });
    expect(echoed.state.sharing).toEqual({ confirmed: 'paused', desired: null });
    expect(echoed.send).toBeNull();
  });
});

function step(state: PresenterCaptureState, event: CaptureEvent) {
  return transition(state, event);
}

function run(state: PresenterCaptureState, ...events: CaptureEvent[]): PresenterCaptureState {
  return events.reduce((current, event) => transition(current, event).state, state);
}

function liveState(): PresenterCaptureState {
  return run(initialCaptureState, { type: 'START', op: 1 }, { type: 'PICKED', op: 1, stream, settings });
}

function confirmedLive(): PresenterCaptureState {
  return run(liveState(), { type: 'SERVER_STATE', sharingState: 'live' });
}
