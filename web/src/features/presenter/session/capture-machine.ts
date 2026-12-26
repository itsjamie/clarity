import type { SharingState } from '@/generated/protocol';
import type { CaptureSettings } from '../media/screen-capture-manager';

/**
 * The presenter's local capture: what this device's screen is doing right now.
 * It is the only source the header, stage and preview render from.
 *
 *   idle       --START(op)-->              acquiring(op, from idle)
 *   paused     --START(op)-->              acquiring(op, from paused)
 *   acquiring  --PICKED(op) with live video--> live (ended video follows FAILED)
 *   acquiring  --FAILED(op)-->             from (idle or paused, as it was)
 *   live       --CHANGE_SOURCE(op)-->      live (source change op in flight)
 *   live       --SOURCE_CHANGED(op)-->     live (new stream)
 *   live       --SOURCE_CHANGE_FAILED(op)--> live (previous stream)
 *   live       --SOUND_ENDED(its stream)-->  live (from now on without sound)
 *   live       --PAUSE(op)-->              suspending(op, paused by you)
 *   live       --TRACK_ENDED(op)-->        suspending(op, paused by the source)
 *   live       --STOP(op)-->               suspending(op, idle)
 *   paused     --STOP-->                   idle
 *   suspending --SUSPENDED(op)-->          target (paused or idle)
 *   any but ended --RELEASED-->            idle    (leave or unmount released it)
 *   any        --ROOM_ENDED(reason)-->     ended   (terminal, with the first reason)
 *
 * Invariants:
 * - Only `live` holds a stream; a preview or a sender never shows a stream
 *   from another state.
 * - At most one operation is in flight. Its `op` lives in the state, and an
 *   async continuation whose `op` is no longer the state's is superseded.
 * - A suspend completes locally whether or not signaling is up; only the
 *   server sync below is deferred.
 */
export type Capture =
  | Resting
  | { kind: 'acquiring'; op: number; from: Resting }
  | {
      kind: 'live';
      stream: MediaStream;
      settings: CaptureSettings;
      /** The op of a Change Source in flight, or `null`. */
      sourceChange: number | null;
    }
  | { kind: 'suspending'; op: number; target: Resting }
  | { kind: 'ended'; reason: EndReason };

/** Somebody closed the room, or its time ran out. */
export type EndReason = 'closed' | 'expired';

/**
 * Nothing is captured. `by` says who paused: you, or the source, when its window closed or the
 * browser's own Stop button ended it.
 */
export type Resting = { kind: 'idle' } | { kind: 'paused'; by: 'you' | 'source' };

/**
 * The room's sharing state as the server knows it, converging on the one the
 * local capture implies.
 *
 *   in sync (desired null) --capture implies s != confirmed-->  desired s  (send s)
 *   desired d              --capture implies s != d-->          desired s  (send s)
 *   desired d              --SERVER_STATE(d)-->                 in sync
 *   in sync                --SERVER_STATE(s != implied)-->      desired implied (send)
 *   any                    --AUTH_SUCCEEDED(s)-->               confirmed s; desired implied (send)
 *   any                    --ROOM_ENDED-->                      in sync
 *
 * Every authentication re-announces the implied state, even when the
 * snapshot agrees: a fresh presenter authentication makes the server reset
 * the room to idle, and that reset may reach viewers after the snapshot.
 *
 * Invariant: whenever `desired` is set, a send of it has been requested; a
 * send that fails while signaling is down stays queued here and is repeated
 * on the next AUTH_SUCCEEDED. The server's echo never changes `Capture`.
 */
export interface SharingSync {
  /** The server's last reported sharing state. */
  confirmed: SharingState;
  /** A state the server still has to confirm, or `null` when in sync. */
  desired: SharingState | null;
}

export interface PresenterCaptureState {
  capture: Capture;
  sharing: SharingSync;
}

export type CaptureEvent =
  | { type: 'START'; op: number }
  | { type: 'PICKED'; op: number; stream: MediaStream; settings: CaptureSettings }
  | { type: 'FAILED'; op: number }
  | { type: 'CHANGE_SOURCE'; op: number }
  | { type: 'SOURCE_CHANGED'; op: number; stream: MediaStream; settings: CaptureSettings }
  | { type: 'SOURCE_CHANGE_FAILED'; op: number }
  | { type: 'SOUND_ENDED'; stream: MediaStream }
  | { type: 'PAUSE'; op: number }
  | { type: 'STOP'; op: number }
  | { type: 'TRACK_ENDED'; op: number }
  | { type: 'SUSPENDED'; op: number }
  | { type: 'RELEASED' }
  | { type: 'ROOM_ENDED'; reason: EndReason }
  | { type: 'SERVER_STATE'; sharingState: SharingState }
  | { type: 'AUTH_SUCCEEDED'; sharingState: SharingState };

export interface CaptureTransition {
  state: PresenterCaptureState;
  /** A sharing state to send to the server now, or `null`. */
  send: SharingState | null;
}

export const initialCaptureState: PresenterCaptureState = {
  capture: { kind: 'idle' },
  sharing: { confirmed: 'idle', desired: null },
};

export function transition(
  state: PresenterCaptureState,
  event: CaptureEvent,
): CaptureTransition {
  switch (event.type) {
    case 'SERVER_STATE':
      return serverState(state, event.sharingState);
    case 'AUTH_SUCCEEDED':
      return announce(state.capture, event.sharingState);
    case 'ROOM_ENDED':
      if (state.capture.kind === 'ended') return { state, send: null };
      return {
        state: {
          capture: { kind: 'ended', reason: event.reason },
          sharing: { confirmed: state.sharing.confirmed, desired: null },
        },
        send: null,
      };
    default: {
      const capture = nextCapture(state.capture, event);
      if (capture === state.capture) return { state, send: null };
      return follow(state, capture);
    }
  }
}

/** The sharing state the server should hold for a capture. */
export function impliedSharingState(capture: Capture): SharingState {
  switch (capture.kind) {
    case 'live':
      return 'live';
    case 'paused':
      return 'paused';
    case 'acquiring':
      return capture.from.kind;
    case 'suspending':
      return capture.target.kind;
    case 'idle':
    case 'ended':
      return 'idle';
  }
}

/** The op of the operation in flight, or `null` when none is. */
export function captureOperation(capture: Capture): number | null {
  switch (capture.kind) {
    case 'acquiring':
    case 'suspending':
      return capture.op;
    case 'live':
      return capture.sourceChange;
    default:
      return null;
  }
}

function nextCapture(capture: Capture, event: CaptureEvent): Capture {
  switch (event.type) {
    case 'START':
      return capture.kind === 'idle' || capture.kind === 'paused'
        ? { kind: 'acquiring', op: event.op, from: capture }
        : capture;
    case 'PICKED':
      return capture.kind === 'acquiring' && capture.op === event.op
        ? { kind: 'live', stream: event.stream, settings: event.settings, sourceChange: null }
        : capture;
    case 'FAILED':
      return capture.kind === 'acquiring' && capture.op === event.op ? capture.from : capture;
    case 'CHANGE_SOURCE':
      return capture.kind === 'live' && capture.sourceChange === null
        ? { ...capture, sourceChange: event.op }
        : capture;
    case 'SOURCE_CHANGED':
      return capture.kind === 'live' && capture.sourceChange === event.op
        ? { kind: 'live', stream: event.stream, settings: event.settings, sourceChange: null }
        : capture;
    case 'SOURCE_CHANGE_FAILED':
      return capture.kind === 'live' && capture.sourceChange === event.op
        ? { ...capture, sourceChange: null }
        : capture;
    case 'SOUND_ENDED':
      return capture.kind === 'live' && capture.stream === event.stream && capture.settings.hasAudio
        ? { ...capture, settings: { ...capture.settings, hasAudio: false } }
        : capture;
    case 'PAUSE':
    case 'TRACK_ENDED': {
      const by = event.type === 'PAUSE' ? 'you' : 'source';
      return capture.kind === 'live'
        ? { kind: 'suspending', op: event.op, target: { kind: 'paused', by } }
        : capture;
    }
    case 'STOP':
      if (capture.kind === 'live') return { kind: 'suspending', op: event.op, target: { kind: 'idle' } };
      return capture.kind === 'paused' ? { kind: 'idle' } : capture;
    case 'SUSPENDED':
      return capture.kind === 'suspending' && capture.op === event.op ? capture.target : capture;
    case 'RELEASED':
      return capture.kind === 'ended' || capture.kind === 'idle' ? capture : { kind: 'idle' };
    default:
      return capture;
  }
}

/** Moves the sync's target to the state a changed capture implies. */
function follow(state: PresenterCaptureState, capture: Capture): CaptureTransition {
  const implied = impliedSharingState(capture);
  const target = state.sharing.desired ?? state.sharing.confirmed;
  if (implied === target) return { state: { capture, sharing: state.sharing }, send: null };
  // Even when `implied` equals `confirmed`, an update still in flight would
  // land after it, so the implied state is sent again.
  return {
    state: { capture, sharing: { confirmed: state.sharing.confirmed, desired: implied } },
    send: implied,
  };
}

function serverState(state: PresenterCaptureState, sharingState: SharingState): CaptureTransition {
  const { desired } = state.sharing;
  if (desired === sharingState) {
    return { state: { capture: state.capture, sharing: { confirmed: sharingState, desired: null } }, send: null };
  }
  if (desired !== null || state.capture.kind === 'ended') {
    // An earlier update's echo, or a change the server made before ours lands.
    return { state: { capture: state.capture, sharing: { confirmed: sharingState, desired } }, send: null };
  }
  return reconcile(state.capture, sharingState);
}

/** Corrects the server only where it disagrees with the capture. */
function reconcile(capture: Capture, confirmed: SharingState): CaptureTransition {
  const implied = impliedSharingState(capture);
  if (capture.kind === 'ended' || implied === confirmed) {
    return { state: { capture, sharing: { confirmed, desired: null } }, send: null };
  }
  return { state: { capture, sharing: { confirmed, desired: implied } }, send: implied };
}

/** Tells the server the capture's state whatever it reported. */
function announce(capture: Capture, confirmed: SharingState): CaptureTransition {
  if (capture.kind === 'ended') {
    return { state: { capture, sharing: { confirmed, desired: null } }, send: null };
  }
  const implied = impliedSharingState(capture);
  return { state: { capture, sharing: { confirmed, desired: implied } }, send: implied };
}
