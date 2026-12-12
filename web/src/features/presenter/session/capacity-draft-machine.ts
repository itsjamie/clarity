import type { RequestFailureReason } from './notice-machine';

/**
 * The "Max viewers" field.
 *
 *   pristine   --EDITED(v)-->            editing(v)
 *   editing    --EDITED(v)-->            editing(v), error cleared
 *   editing    --SUBMITTED(id, v)-->     submitting(v, id)
 *   editing    --UNSENT(v)-->            editing(v, not-connected)
 *   submitting --ACKNOWLEDGED(id)-->     pristine
 *   submitting --FAILED(id, code)-->     editing(v, code)
 *   submitting --EDITED(v)-->            editing(v)   (the old request's reply is ignored)
 *   submitting --AUTH_SUCCEEDED-->       editing(v)   (its reply may have been lost)
 *
 * Invariant: only `pristine` shows the room's current limit, so a room
 * snapshot never overwrites what the presenter is typing; replies whose
 * request id is not the one being submitted change nothing.
 */
export type CapacityDraft =
  | { kind: 'pristine' }
  | { kind: 'editing'; value: string; error: RequestFailureReason | null }
  | { kind: 'submitting'; value: string; requestId: string };

export type CapacityDraftEvent =
  | { type: 'EDITED'; value: string }
  | { type: 'SUBMITTED'; requestId: string; value: string }
  | { type: 'UNSENT'; value: string }
  | { type: 'ACKNOWLEDGED'; requestId: string }
  | { type: 'FAILED'; requestId: string; reason: RequestFailureReason }
  | { type: 'AUTH_SUCCEEDED' };

export function capacityDraftTransition(
  draft: CapacityDraft,
  event: CapacityDraftEvent,
): CapacityDraft {
  switch (event.type) {
    case 'EDITED':
      return { kind: 'editing', value: event.value, error: null };
    case 'SUBMITTED':
      return { kind: 'submitting', value: event.value, requestId: event.requestId };
    case 'UNSENT':
      return { kind: 'editing', value: event.value, error: 'not-connected' };
    case 'ACKNOWLEDGED':
      return draft.kind === 'submitting' && draft.requestId === event.requestId
        ? { kind: 'pristine' }
        : draft;
    case 'FAILED':
      return draft.kind === 'submitting' && draft.requestId === event.requestId
        ? { kind: 'editing', value: draft.value, error: event.reason }
        : draft;
    case 'AUTH_SUCCEEDED':
      return draft.kind === 'submitting'
        ? { kind: 'editing', value: draft.value, error: null }
        : draft;
  }
}

/** The text the field shows. */
export function capacityDraftValue(draft: CapacityDraft, maximumViewers: number | null): string {
  if (draft.kind !== 'pristine') return draft.value;
  return maximumViewers === null ? '' : String(maximumViewers);
}
