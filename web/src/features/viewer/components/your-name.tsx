import { useLayoutEffect, useRef, type FormEvent, type KeyboardEvent, type ReactNode, type Ref } from 'react';

import { Button } from '@/components/ui/button';
import { Field, TextInput } from '@/components/ui/field';
import { returnFocus } from '@/components/ui/focus';
import { CHAT_MAX_SENDER_CHARACTERS } from '@/lib/chat/chat-channel';
import { isComposing } from '@/utils/composition';

import { draftDisplayName, type NameEditor } from '../session/name-editor-machine';
import type { ViewerSession } from '../session/viewer-session';

interface YourNameProps {
  session: ViewerSession;
  editor: NameEditor;
  name: string | null;
  /** The name this browser goes by elsewhere, offered to a viewer who has none here. */
  suggestion: string;
  /** What shows while nothing is edited, given what its button needs to start. */
  children: (edit: { ref: Ref<HTMLButtonElement>; onClick: () => void }) => ReactNode;
}

/** The name a viewer goes by in this room, and a small form in its place to change it. */
export function YourName({ session, editor, name, suggestion, children }: YourNameProps) {
  const opener = useRef<HTMLButtonElement>(null);
  const editing = editor.kind !== 'closed';
  const wasEditing = useRef(editing);
  useLayoutEffect(() => {
    if (wasEditing.current && !editing && document.activeElement === document.body) returnFocus(opener.current);
    wasEditing.current = editing;
  }, [editing]);

  if (!editing) return children({ ref: opener, onClick: () => session.openNameEditor(suggestion) });

  const saving = editor.kind === 'saving';
  const submit = (event: FormEvent) => {
    event.preventDefault();
    session.saveDisplayName();
  };
  const escape = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || isComposing(event.nativeEvent)) return;
    // It leaves the field, and nothing under it.
    event.stopPropagation();
    session.cancelNameEdit();
  };
  return (
    <form className="name-form" onSubmit={submit} onKeyDown={escape}>
      <Field label="Your name" error={editor.kind === 'editing' ? editor.error : undefined}>
        {(control) => (
          <TextInput
            {...control}
            autoFocus
            size="md"
            autoComplete="name"
            maxLength={CHAT_MAX_SENDER_CHARACTERS}
            readOnly={saving}
            value={editor.draft}
            onChange={(event) => session.changeNameDraft(event.currentTarget.value)}
          />
        )}
      </Field>
      <div>
        <Button type="submit" variant="primary" busy={saving} disabled={draftDisplayName(editor.draft) === name}>
          Save
        </Button>
        <Button variant="ghost" onClick={() => session.cancelNameEdit()}>Cancel</Button>
      </div>
    </form>
  );
}
