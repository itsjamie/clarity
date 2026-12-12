/**
 * The viewer's in-room name editor.
 *
 *   closed ──open──▶ editing (draft = the current name, no error)
 *   editing ──change──▶ editing (error cleared)
 *   editing ──submit──▶ saving
 *   saving ──saved (same request)──▶ closed
 *   saving ──failed (same request) | send-failed──▶ editing (draft kept, error)
 *   saving ──authenticated──▶ closed if the server-known name is the draft, else editing (error)
 *   editing | saving ──cancel──▶ closed
 *
 * Invariants: an error is only ever shown for the save that produced it, so
 * reopening the editor starts clean. `saving` always ends: a reply to a
 * request sent on a socket that then dropped never arrives, so the next
 * authentication (whose snapshot says what the server kept) settles it.
 */
export type NameEditor =
  | { kind: 'closed' }
  | { kind: 'editing'; draft: string; error?: string }
  | { kind: 'saving'; draft: string; requestId: string };

export type NameEditorEvent =
  | { type: 'open'; current: string | null }
  | { type: 'change'; draft: string }
  | { type: 'cancel' }
  | { type: 'submit'; requestId: string }
  | { type: 'saved'; requestId: string }
  | { type: 'failed'; requestId: string; error: string }
  | { type: 'send-failed'; error: string }
  | { type: 'authenticated'; displayName: string | null };

export const CLOSED_NAME_EDITOR: NameEditor = { kind: 'closed' };

export const NAME_NOT_SAVED =
  'The connection dropped before the name was saved. Try again.';

/** The display name a draft saves as: trimmed, and `null` when empty. */
export function draftDisplayName(draft: string): string | null {
  return draft.trim() || null;
}

/** The pure transition function; returns `editor` itself when nothing changes. */
export function nameEditorTransition(editor: NameEditor, event: NameEditorEvent): NameEditor {
  switch (event.type) {
    case 'open':
      return editor.kind === 'closed' ? { kind: 'editing', draft: event.current ?? '' } : editor;
    case 'change':
      return editor.kind === 'editing' ? { kind: 'editing', draft: event.draft } : editor;
    case 'cancel':
      return editor.kind === 'closed' ? editor : CLOSED_NAME_EDITOR;
    case 'submit':
      return editor.kind === 'editing'
        ? { kind: 'saving', draft: editor.draft, requestId: event.requestId }
        : editor;
    case 'saved':
      return editor.kind === 'saving' && editor.requestId === event.requestId
        ? CLOSED_NAME_EDITOR
        : editor;
    case 'failed':
      return editor.kind === 'saving' && editor.requestId === event.requestId
        ? { kind: 'editing', draft: editor.draft, error: event.error }
        : editor;
    case 'send-failed':
      return editor.kind === 'saving'
        ? { kind: 'editing', draft: editor.draft, error: event.error }
        : editor;
    case 'authenticated':
      if (editor.kind !== 'saving') return editor;
      return draftDisplayName(editor.draft) === event.displayName
        ? CLOSED_NAME_EDITOR
        : { kind: 'editing', draft: editor.draft, error: NAME_NOT_SAVED };
  }
}
