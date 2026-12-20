import type { WebRtcMetrics } from '@/lib/webrtc/stats-collector';

/**
 * One sample per viewer session. The first admitted live share starts the
 * clock. The first observed decoded frame stops it. Later stats can supply
 * a missing route. Ending is terminal and stale samples have no effect.
 */
export type Playback =
  | { kind: 'idle' }
  | { kind: 'waiting'; since: number }
  | { kind: 'awaiting-path' }
  | { kind: 'complete' }
  | { kind: 'ended' };

type Event = 'started' | 'frame_under_3s' | 'frame_3_to_10s' | 'frame_over_10s'
  | 'direct' | 'relay' | 'failed' | 'interrupted';

export type Observation = 'live' | 'end' | 'interrupted' | 'failed'
  | Pick<WebRtcMetrics, 'frames' | 'candidatePath'>;

export function observePlayback(state: Playback, input: Observation, now: number): [Playback, Event[]] {
  if (state.kind === 'ended') return [state, []];
  if (input === 'end') return [{ kind: 'ended' }, []];
  if (input === 'live' && state.kind === 'idle') return [{ kind: 'waiting', since: now }, ['started']];
  if (input === 'failed' || input === 'interrupted') {
    return [state, state.kind === 'idle' ? [] : [input]];
  }
  if (typeof input === 'string' || state.kind === 'idle' || state.kind === 'complete') return [state, []];
  const events: Event[] = [];
  if (state.kind === 'waiting') {
    if (!input.frames) return [state, []];
    const elapsed = now - state.since;
    events.push(elapsed < 3000 ? 'frame_under_3s' : elapsed <= 10000 ? 'frame_3_to_10s' : 'frame_over_10s');
  }
  if (input.candidatePath === 'direct' || input.candidatePath === 'relay') {
    events.push(input.candidatePath);
    return [{ kind: 'complete' }, events];
  }
  return [{ kind: 'awaiting-path' }, events];
}
