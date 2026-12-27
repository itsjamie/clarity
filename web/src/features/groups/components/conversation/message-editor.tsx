import { useEffect, useId, useLayoutEffect, useRef } from 'react';
import { Button } from '@/components/ui/button';
import { TextArea } from '@/components/ui/field';
import type { ChannelMessage } from '@/generated/protocol';
import { touchFirst } from '@/hooks/use-media';
import { isComposing } from '@/utils/composition';
import { validMessage, type Conversation } from '../../session/channel-machine';
import type { Editor } from '../../session/drafts-machine';
import { explain } from '../../session/errors';
import { wordsOfFile } from '../../session/file-machine';
import { useGroupsSession } from '../../session/groups-context';
import { coded, type Names } from './mention-names';
import { excess } from './message-length';

interface MessageEditorProps {
  at: Conversation;
  editor: Extract<Editor, { kind: 'editing' | 'saving' }>;
  /** What everyone sees now. */
  original: ChannelMessage;
  names: Names;
  /** Takes the cursor on opening. An edit that was left open does not. */
  focus: boolean;
  /** This goes away, saved or not, and maybe with the focus. */
  onDone: (focused: boolean) => void;
}

/** Changes an own message in place. The unsaved text belongs to the draft of
 * the conversation, so it survives a look around. */
export function MessageEditor({ at, editor, original, names, focus, onDone }: MessageEditorProps) {
  const session = useGroupsSession();
  const input = useRef<HTMLTextAreaElement>(null);
  const form = useRef<HTMLFormElement>(null);
  const done = useRef(onDone);
  useEffect(() => { done.current = onDone; });
  useLayoutEffect(() => {
    const node = form.current!;
    // It stays through a save, so a refused one goes on where it was.
    return () => done.current(node.contains(document.activeElement));
  }, []);
  const saving = editor.kind === 'saving';
  const { typed, body } = editor;
  // With a file there may be no words.
  const wordless = wordsOfFile(original);
  const failure = editor.kind === 'editing' ? editor.failure : undefined;
  const over = excess(body);
  const valid = validMessage(body);
  const note = useId();
  const problem = !body.trim() ? 'Enter a message or cancel the edit.'
    : !valid ? 'This message has characters that can’t be sent.'
      : failure && 'Not saved. ' + explain({ type: 'editMessage' }, failure);
  useEffect(() => {
    const field = input.current;
    if (!focus || !field) return;
    // The history brings it into view itself, and would take this for a reader who scrolls.
    field.focus({ preventScroll: true });
    field.setSelectionRange(field.value.length, field.value.length);
  }, [focus]);
  const cancel = () => session.draft(at, { kind: 'editor', event: { kind: 'cancel' } });
  const save = () => {
    if (saving || !valid) return;
    if (body === original.body) return cancel();
    session.saveEdit(at);
  };
  return (
    <form ref={form} className="message-editor" onSubmit={event => {
      event.preventDefault();
      save();
    }}>
      <TextArea ref={input} autoGrow aria-label="Edit message" placeholder={wordless && 'Say something about this file'} value={typed} readOnly={saving}
        aria-invalid={!valid || undefined} aria-describedby={over || problem ? note : undefined}
        onChange={({ target: { value } }) => session.draft(at, { kind: 'editor', event: {
          kind: 'input', typed: value, body: wordless && !value.trim() ? wordless : coded(value, names),
        } })}
        onKeyDown={event => {
          if (isComposing(event.nativeEvent)) return;
          if (event.key === 'Escape') {
            event.stopPropagation();
            cancel();
          } else if (event.key === 'Enter' && !event.shiftKey && !touchFirst()) {
            event.preventDefault();
            save();
          }
        }} />
      <div className="actions">
        <Button type="submit" size="sm" variant="primary" busy={saving} disabled={!valid}>Save</Button>
        <Button size="sm" disabled={saving} onClick={cancel}>Cancel</Button>
        {over ? <span id={note} className="message-editor__note"><span role="alert">Too long</span> by {over}. Shorten it to save it.</span>
          : problem && <span id={note} className="message-editor__note" role="alert">{problem}</span>}
      </div>
    </form>
  );
}
