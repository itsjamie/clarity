import {
  useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState,
  type FormEvent, type KeyboardEvent, type ReactNode, type RefObject,
} from 'react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { TextArea } from '@/components/ui/field';
import { MessageBox } from '@/components/ui/message-box';
import { touchFirst } from '@/hooks/use-media';
import { useSessionState } from '@/hooks/use-session-state';
import { fitsChat } from '@/lib/chat/chat-channel';
import { groupChat, type ChatGroup } from '@/lib/chat/chat-groups';
import type { ChatLog } from '@/lib/chat/chat-log';
import { isComposing } from '@/utils/composition';

import { chatFollowTransition, FOLLOWING, newsBelow } from './chat-follow-machine';

/** Closer to the end than this counts as being there. */
const END_PX = 32;

interface RoomChatProps {
  log: ChatLog;
  /** Sends a line. `false` when it cannot go out, and then the text stays in the field. */
  onSend: (text: string) => boolean;
  composer: RefObject<HTMLTextAreaElement | null>;
  /** Above the field, such as who you are writing as. */
  children?: ReactNode;
}

/** The room's chat. It lasts as long as the room and is kept nowhere. */
export function RoomChat({ log, onSend, composer, children }: RoomChatProps) {
  const { entries } = useSessionState(log);
  const groups = useMemo(() => groupChat(entries), [entries]);
  const [follow, dispatch] = useReducer(chatFollowTransition, FOLLOWING);
  const list = useRef<HTMLDivElement>(null);
  const following = follow.kind === 'following';
  const latest = entries.at(-1)?.id ?? 0;

  useLayoutEffect(() => {
    if (following) scrollToEnd(list.current);
  }, [entries, following]);
  // An on-screen keyboard or a longer draft takes space from the list.
  useEffect(() => {
    if (!following || !list.current) return;
    const observer = new ResizeObserver(() => scrollToEnd(list.current));
    observer.observe(list.current);
    return () => observer.disconnect();
  }, [following]);

  return (
    <div className="room-chat">
      <div className="room-chat__history">
        <div
          ref={list}
          role="log"
          aria-label="Room chat"
          tabIndex={0}
          className="room-chat__list"
          onScroll={(event) => dispatch({ kind: 'scrolled', atEnd: isAtEnd(event.currentTarget), latest })}
        >
          {groups.length > 0
            ? groups.map((group) => <Group key={group.id} group={group} />)
            : <p className="room-chat__event">No messages yet</p>}
        </div>
        {!following && (
          <Button
            size="sm"
            icon="arrow-down"
            className="room-chat__jump"
            onClick={() => {
              list.current?.focus({ preventScroll: true });
              dispatch({ kind: 'scrolled', atEnd: true, latest });
            }}
          >
            Jump to latest <Badge count={newsBelow(follow, entries)} />
          </Button>
        )}
      </div>
      {children}
      <Composer log={log} onSend={onSend} field={composer} onSent={() => dispatch({ kind: 'sent' })} />
    </div>
  );
}

function Group({ group }: { group: ChatGroup }) {
  if (group.kind === 'system') return <p className="room-chat__event">{group.text}</p>;
  return (
    <div className="room-chat__group">
      <p className="room-chat__sender">
        <strong>{group.sender}</strong> <time>{SHORT_TIME.format(group.at)}</time>
      </p>
      {group.lines.map((line) => <p key={line.id} className="room-chat__line">{line.text}</p>)}
    </div>
  );
}

const SHORT_TIME = new Intl.DateTimeFormat(undefined, { timeStyle: 'short' });

function Composer({ log, onSend, field, onSent }: {
  log: ChatLog;
  onSend: (text: string) => boolean;
  field: RefObject<HTMLTextAreaElement | null>;
  onSent: () => void;
}) {
  const { draft } = useSessionState(log);
  // The text that last did not go out. What is wrong with it goes away as soon as it changes.
  const [refused, setRefused] = useState('');
  const text = draft.trim();
  const problem = !fitsChat(text) ? 'Too long to send. Shorten it or send it in parts.'
    : text !== '' && draft === refused ? 'Not sent. Try again in a moment.'
    : null;

  const send = () => {
    if (!text || !fitsChat(text)) return;
    if (!onSend(text)) {
      setRefused(draft);
      return;
    }
    log.editDraft('');
    onSent();
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    send();
    // The button is off again, and a keyboard would lose its place with it.
    if (event.currentTarget.contains(document.activeElement)) field.current?.focus();
  };
  const press = (event: KeyboardEvent) => {
    // On a touch keyboard Return is the only way to a new line, and the button sends.
    if (event.key !== 'Enter' || event.shiftKey || isComposing(event.nativeEvent) || touchFirst()) return;
    event.preventDefault();
    send();
  };
  return (
    <form className="room-composer" onSubmit={submit}>
      <MessageBox ready={text !== '' && fitsChat(text)}>
        <TextArea
          ref={field}
          bare
          autoGrow
          maxRows={6}
          aria-label="Message the room"
          aria-describedby="room-composer-caption"
          placeholder="Message the room"
          value={draft}
          onChange={(event) => log.editDraft(event.currentTarget.value)}
          onKeyDown={press}
        />
      </MessageBox>
      {/* A new element for a problem. Screen readers may miss a role that changes in place. */}
      <p
        key={problem ? 'problem' : 'audience'}
        id="room-composer-caption"
        role={problem ? 'alert' : undefined}
        className="room-composer__caption"
      >
        {problem ?? 'Everyone here sees this. Nothing is saved.'}
      </p>
    </form>
  );
}

function scrollToEnd(list: HTMLElement | null) {
  if (list) list.scrollTop = list.scrollHeight;
}

function isAtEnd({ scrollHeight, scrollTop, clientHeight }: HTMLElement): boolean {
  return scrollHeight - scrollTop - clientHeight < END_PX;
}
