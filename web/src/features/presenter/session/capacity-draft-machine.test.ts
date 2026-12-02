import {
  capacityDraftTransition,
  capacityDraftValue,
  type CapacityDraft,
  type CapacityDraftEvent,
} from './capacity-draft-machine';

describe('capacity draft machine', () => {
  it('shows the room limit only while pristine', () => {
    expect(capacityDraftValue({ kind: 'pristine' }, 4)).toBe('4');
    expect(capacityDraftValue({ kind: 'pristine' }, null)).toBe('');
    expect(capacityDraftValue({ kind: 'editing', value: '6', error: null }, 4)).toBe('6');
    expect(capacityDraftValue({ kind: 'submitting', value: '6', requestId: 'r' }, 4)).toBe('6');
  });

  it('keeps what the presenter typed while room events arrive', () => {
    // Snapshots change the room limit, not the draft: only pristine reads it.
    const editing = run({ kind: 'pristine' }, { type: 'EDITED', value: '7' });
    expect(capacityDraftValue(editing, 4)).toBe('7');
    expect(capacityDraftValue(editing, 5)).toBe('7');
  });

  it('returns to pristine when its own request is acknowledged', () => {
    const submitting = run(
      { kind: 'pristine' },
      { type: 'EDITED', value: '6' },
      { type: 'SUBMITTED', requestId: 'capacity-1', value: '6' },
    );
    expect(submitting).toEqual({ kind: 'submitting', value: '6', requestId: 'capacity-1' });
    expect(run(submitting, { type: 'ACKNOWLEDGED', requestId: 'other' })).toBe(submitting);
    expect(run(submitting, { type: 'ACKNOWLEDGED', requestId: 'capacity-1' })).toEqual({ kind: 'pristine' });
  });

  it('keeps the value and the reason beside the field when the request fails', () => {
    const failed = run(
      { kind: 'pristine' },
      { type: 'SUBMITTED', requestId: 'capacity-1', value: '9' },
      { type: 'FAILED', requestId: 'capacity-1', reason: 'invalid_capacity' },
    );
    expect(failed).toEqual({ kind: 'editing', value: '9', error: 'invalid_capacity' });
    expect(run(failed, { type: 'EDITED', value: '3' })).toEqual({ kind: 'editing', value: '3', error: null });
  });

  it('reports a submit that could not be sent', () => {
    expect(run({ kind: 'pristine' }, { type: 'UNSENT', value: '5' }))
      .toEqual({ kind: 'editing', value: '5', error: 'not-connected' });
  });

  it('ignores the reply to a submit the presenter typed over', () => {
    const retyped = run(
      { kind: 'pristine' },
      { type: 'SUBMITTED', requestId: 'capacity-1', value: '6' },
      { type: 'EDITED', value: '8' },
    );
    expect(run(retyped, { type: 'ACKNOWLEDGED', requestId: 'capacity-1' })).toBe(retyped);
    expect(run(retyped, { type: 'FAILED', requestId: 'capacity-1', reason: 'internal' })).toBe(retyped);
  });

  it('gives a submit back to the presenter after a new authentication', () => {
    expect(run(
      { kind: 'submitting', value: '6', requestId: 'capacity-1' },
      { type: 'AUTH_SUCCEEDED' },
    )).toEqual({ kind: 'editing', value: '6', error: null });
    const pristine: CapacityDraft = { kind: 'pristine' };
    expect(run(pristine, { type: 'AUTH_SUCCEEDED' })).toBe(pristine);
  });
});

function run(draft: CapacityDraft, ...events: CapacityDraftEvent[]): CapacityDraft {
  return events.reduce(capacityDraftTransition, draft);
}
