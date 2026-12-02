import {
  CLOSED_NAME_EDITOR,
  draftDisplayName,
  NAME_NOT_SAVED,
  nameEditorTransition,
  type NameEditor,
  type NameEditorEvent,
} from './name-editor-machine';

function run(editor: NameEditor, ...events: NameEditorEvent[]): NameEditor {
  return events.reduce(nameEditorTransition, editor);
}

const saving: NameEditor = { kind: 'saving', draft: 'Ada ', requestId: 'r1' };

describe('name editor machine', () => {
  it('opens on the current name and edits the draft', () => {
    expect(run(CLOSED_NAME_EDITOR, { type: 'open', current: 'Ada' }, { type: 'change', draft: 'Ada L' }))
      .toEqual({ kind: 'editing', draft: 'Ada L' });
    expect(nameEditorTransition(CLOSED_NAME_EDITOR, { type: 'open', current: null }))
      .toEqual({ kind: 'editing', draft: '' });
  });

  it('saves and closes when the reply names the same request', () => {
    const submitted = run(CLOSED_NAME_EDITOR, { type: 'open', current: null }, { type: 'change', draft: 'Ada' }, { type: 'submit', requestId: 'r1' });
    expect(submitted).toEqual({ kind: 'saving', draft: 'Ada', requestId: 'r1' });
    expect(nameEditorTransition(submitted, { type: 'saved', requestId: 'other' })).toBe(submitted);
    expect(nameEditorTransition(submitted, { type: 'saved', requestId: 'r1' })).toBe(CLOSED_NAME_EDITOR);
  });

  it('returns to editing with the error when the save fails', () => {
    expect(nameEditorTransition(saving, { type: 'failed', requestId: 'r1', error: 'Too long.' }))
      .toEqual({ kind: 'editing', draft: 'Ada ', error: 'Too long.' });
    expect(nameEditorTransition(saving, { type: 'failed', requestId: 'r2', error: 'x' })).toBe(saving);
    expect(nameEditorTransition(saving, { type: 'send-failed', error: 'Offline.' }))
      .toEqual({ kind: 'editing', draft: 'Ada ', error: 'Offline.' });
  });

  it('settles a save interrupted by a dropped socket on the next authentication', () => {
    // The reply to a request sent on a dropped socket never arrives.
    expect(nameEditorTransition(saving, { type: 'authenticated', displayName: 'Ada' })).toBe(CLOSED_NAME_EDITOR);
    expect(nameEditorTransition(saving, { type: 'authenticated', displayName: null }))
      .toEqual({ kind: 'editing', draft: 'Ada ', error: NAME_NOT_SAVED });
  });

  it('reopens without the previous error', () => {
    const failed = nameEditorTransition(saving, { type: 'failed', requestId: 'r1', error: 'Too long.' });
    const reopened = run(failed, { type: 'cancel' }, { type: 'open', current: 'Ada' });
    expect(reopened).toEqual({ kind: 'editing', draft: 'Ada' });
  });

  it('clears the error once the draft changes', () => {
    const failed: NameEditor = { kind: 'editing', draft: 'Ada', error: 'Too long.' };
    expect(nameEditorTransition(failed, { type: 'change', draft: 'Ad' })).toEqual({ kind: 'editing', draft: 'Ad' });
  });

  it('cancels from editing or saving, and ignores events that do not apply', () => {
    expect(nameEditorTransition(saving, { type: 'cancel' })).toBe(CLOSED_NAME_EDITOR);
    expect(nameEditorTransition(CLOSED_NAME_EDITOR, { type: 'submit', requestId: 'r1' })).toBe(CLOSED_NAME_EDITOR);
    expect(nameEditorTransition(saving, { type: 'change', draft: 'x' })).toBe(saving);
    expect(nameEditorTransition(saving, { type: 'open', current: 'x' })).toBe(saving);
  });

  it('saves a blank draft as no name', () => {
    expect(draftDisplayName('  ')).toBeNull();
    expect(draftDisplayName(' Ada ')).toBe('Ada');
  });
});
