import {
  createRoomFormTransition,
  EDITING_CREATE_ROOM_FORM,
  type CreateRoomFormEvent,
  type CreateRoomFormState,
} from './create-room-form-machine';

function run(state: CreateRoomFormState, ...events: CreateRoomFormEvent[]): CreateRoomFormState {
  return events.reduce(createRoomFormTransition, state);
}

describe('create-room form machine', () => {
  it('asks to review a changed selection only before the request goes out', () => {
    const review = run(EDITING_CREATE_ROOM_FORM, { type: 'selectionChanged' });
    expect(review).toEqual({ kind: 'editing', error: 'Your friends list changed. Review who can join and try again.' });
    const submitting = run(review, { type: 'submit' });
    expect(submitting).toEqual({ kind: 'submitting' });
    expect(run(submitting, { type: 'selectionChanged' })).toBe(submitting);
    const created = run(submitting, { type: 'created' });
    expect(run(created, { type: 'selectionChanged' })).toBe(created);
  });

  it('submits from editing and is created once the room exists', () => {
    expect(run(EDITING_CREATE_ROOM_FORM, { type: 'submit' })).toEqual({ kind: 'submitting' });
    expect(run(EDITING_CREATE_ROOM_FORM, { type: 'submit' }, { type: 'created' })).toEqual({ kind: 'created' });
  });

  it('returns to editing with the error when creation fails', () => {
    expect(run(EDITING_CREATE_ROOM_FORM, { type: 'submit' }, { type: 'failed', error: 'Server down.' }))
      .toEqual({ kind: 'editing', error: 'Server down.' });
  });

  it('clears a previous error on the next submit', () => {
    expect(createRoomFormTransition({ kind: 'editing', error: 'Server down.' }, { type: 'submit' }))
      .toEqual({ kind: 'submitting' });
  });

  it('never submits again once a room was created', () => {
    const created = run(EDITING_CREATE_ROOM_FORM, { type: 'submit' }, { type: 'created' });
    expect(run(created, { type: 'submit' }, { type: 'failed', error: 'late' })).toBe(created);
  });

  it('ignores a second submit while one is in flight', () => {
    const submitting = createRoomFormTransition(EDITING_CREATE_ROOM_FORM, { type: 'submit' });
    expect(createRoomFormTransition(submitting, { type: 'submit' })).toBe(submitting);
  });
});
