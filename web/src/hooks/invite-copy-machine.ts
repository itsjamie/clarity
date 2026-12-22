/** Idle starts a clipboard request. Only its own completion may show
 * copied or manual. A matching timeout or dismissal returns to idle.
 * No terminal state. Request identity isolates retries. Mount a fresh
 * instance for each room or group value so late writes cannot confirm it. */
export type InviteCopy =
  | { kind: 'idle' }
  | { kind: 'copying' | 'copied' | 'manual'; request: symbol };

type CopyEvent = { kind: 'start' | 'success' | 'blocked' | 'reset'; request: symbol };

export function inviteCopyTransition(state: InviteCopy, event: CopyEvent): InviteCopy {
  const { request } = event;
  if (event.kind === 'start') return { kind: 'copying', request };
  if (state.kind === 'idle' || state.request !== request) return state;
  if (event.kind === 'reset') return { kind: 'idle' };
  if (state.kind !== 'copying') return state;
  return { kind: event.kind === 'success' ? 'copied' : 'manual', request };
}
