import { memo, useEffect, useRef, useState, type MouseEvent } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import type { Say } from '@/components/ui/said';
import type { ChannelMessage, ReplyPreview } from '@/generated/protocol';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { emojiName } from '@/lib/emoji/emoji-list';
import { rememberEmoji } from '@/lib/emoji/recent-emoji';
import { takesReactions, type Conversation } from '../../session/channel-machine';
import type { Editor } from '../../session/drafts-machine';
import { wordsOfFile } from '../../session/file-machine';
import { useReactions } from '../../session/groups-context';
import { Attachment } from './attachment';
import type { CardPlace } from './card-machine';
import type { Goal } from './jump-machine';
import { MessageEditor } from './message-editor';
import { clock, dateOf, fullTime } from './message-rows';
import { copyable } from './message-text';
import { MessageTools } from './message-tools';
import { MessageText } from './message-text-view';
import { ReactionChips } from './reaction-chips';
import { isFull, shownReactions, steady, type ShownReaction } from './reactions';
import { TabStop, useTabStop, type Stop } from './tab-stop';
import { Trouble } from './trouble';
import type { People } from './use-people';

/** How long the reactions keep their places after a press. */
const STEADY_MS = 1_000;

interface MessageProps {
  at: Conversation;
  message: ChannelMessage;
  grouped: boolean;
  people: People;
  /** The open editor of the conversation, if it is about this message. */
  editor?: Exclude<Editor, { kind: 'reading' | 'retired' }>;
  /** The editor opened just now, so it takes the cursor. */
  opened: boolean;
  /** Whether an editor can open here. There is only one, and it may hold what someone typed. */
  editable: boolean;
  stop: Stop;
  /** Someone was just taken here. */
  found: boolean;
  /** What someone searched for, when this is among the results. */
  term?: string;
  onReply: (message: ChannelMessage) => void;
  onEdit: (message: ChannelMessage) => void;
  /** The editor is gone, and maybe the focus was in it. */
  onEdited: (id: string, focused: boolean) => void;
  /** Shows who wrote it, or puts that away again. */
  onCard: (place: CardPlace) => void;
  /** Asks whether to delete it. */
  onDelete: (id: string) => void;
  /** Goes to another message. A key press also takes the focus along. */
  onSeek: (goal: Goal, focus: boolean) => void;
  /** Reads out what a press here did somewhere else. */
  onSay: Say;
}

/** One message. A history has hundreds, so one that did not change stays as it
 * is. Everything it needs comes in its props, and they change only with it. */
export const Message = memo(function Message({ at, message, grouped, people, editor, opened, editable, stop, found, term, onReply, onEdit, onEdited, onCard, onDelete, onSeek, onSay }: MessageProps) {
  const { write } = useInviteCopy();
  const { wishes, failure, retry, press, clear } = useReactions();
  const element = useRef<HTMLDivElement>(null);
  const { id, revision, body, reply } = message;
  const { name, former, member } = people.find(message.author);
  const author = useRef<HTMLButtonElement>(null);
  const mine = message.author === people.you;
  const sent = dateOf(message);
  const file = message.attachment ?? message.media;
  const words = body !== wordsOfFile(message);
  const copies = copyable(body);
  const [shown, hold] = useSteady(shownReactions(message, people.you, wishes));
  const reacting = takesReactions(message) ? {
    shown, few: !message.emojiReactions, full: isFull(shown),
    toggle: (emoji: string) => {
      const active = !shown.some(reaction => reaction.mine && reaction.emoji === emoji);
      if (active) rememberEmoji(emoji);
      hold();
      press(at, message, { emoji, active });
      onSay((active ? 'Reacted with ' : 'Took back ') + emojiName(emoji) + '.');
    },
  } : undefined;
  const card = member && !people.direct ? {
    type: 'button' as const,
    // Focus that leaves an open card closes it, and the click would open it again.
    onMouseDown: (event: MouseEvent) => event.preventDefault(),
    onClick: (event: MouseEvent<HTMLElement>) => onCard({
      code: message.author, anchor: event.currentTarget, origin: author.current!, keyboard: event.detail === 0,
    }),
  } : undefined;
  const time = sent && <time className="message__time" dateTime={sent.toISOString()} title={fullTime(sent)}>{clock(sent)}</time>;
  return (
    <TabStop.Provider value={stop === 'controls'}>
      <div ref={element} className="message" role="article" aria-label={name + (sent ? ', ' + clock(sent) : '')} data-message={id}
        data-grouped={grouped || undefined} data-mentioned={message.mentioned || undefined} data-found={found || undefined} tabIndex={stop === 'none' ? -1 : 0}>
        {reply && <Quote reply={reply} people={people} onSeek={event => {
          if (reply.kind === 'visible') onSeek({ kind: 'original', reply: id, author: reply.author, excerpt: reply.excerpt }, event.detail === 0);
        }} />}
        {grouped ? <span className="message__gutter">{time}</span>
          // Its name does the same for the keyboard.
          : card ? <button {...card} className="message__avatar" tabIndex={-1} aria-hidden="true"><Avatar name={name} size={36} /></button>
            : <Avatar name={name} size={36} />}
        <div className="message__content">
          {!grouped && <p className="message__head">
            {card ? <button {...card} ref={author} className="message__name" tabIndex={stop === 'controls' ? 0 : -1} aria-haspopup="dialog"><bdi>{name}</bdi></button>
              : <bdi className="message__name">{name}</bdi>}
            {former && <code className="quiet">{message.author}</code>}
            {time}
            {message.mentioned && <span className="message__mention">Mentioned you</span>}
          </p>}
          {editor ? <MessageEditor at={at} editor={editor} original={message} names={people.names} focus={opened} onDone={focused => onEdited(id, focused)} /> : words && <MessageText body={body} people={people} edited={!!revision} term={term} />}
          {file && <Attachment at={at} messageId={id} file={file} />}
          <ReactionChips shown={shown} people={people} reacting={reacting} over={element} />
          {failure && <Trouble text={'Your reaction wasn’t saved. ' + failure}>
            {retry ? <Button size="sm" onClick={retry}>Try again</Button> : <Button size="sm" onClick={clear}>OK</Button>}
          </Trouble>}
        </div>
        {!editor && <MessageTools over={element} reacting={reacting} onCopy={words && copies.text ? () => void write(people.named(body)) : undefined}
          onCopyLink={copies.links.length ? () => void write(copies.links.join('\n')) : undefined}
          onShow={term === undefined ? undefined : () => onSeek({ kind: 'message', id }, true)} {...(revision !== undefined && {
            onReply: () => onReply(message),
            ...(mine && {
              onEdit: editable ? () => onEdit(message) : undefined,
              onDelete: () => onDelete(id),
            }),
          })} />}
      </div>
    </TabStop.Provider>
  );
});

/** Reactions that all stay in their places for a moment after each press. */
function useSteady(now: readonly ShownReaction[]) {
  const [places, setPlaces] = useState<readonly string[]>();
  useEffect(() => {
    if (!places) return;
    const timer = window.setTimeout(() => setPlaces(undefined), STEADY_MS);
    return () => window.clearTimeout(timer);
  }, [places]);
  const shown = places ? steady(now, places) : now;
  return [shown, () => setPlaces(shown.map(({ emoji }) => emoji))] as const;
}

/** What a message answers, on one line above it. */
export function Quote({ reply, people, onSeek }: { reply: ReplyPreview; people: People; onSeek?: (event: MouseEvent) => void }) {
  const tabIndex = useTabStop();
  const words = <><span className="sr-only">Reply to </span>{reply.kind === 'visible'
    ? <><bdi className="message__name">{people.find(reply.author).name}</bdi> <bdi>{people.read(reply.excerpt)}</bdi></>
    : 'The original message is gone'}</>;
  return reply.kind === 'visible' && onSeek
    ? <button type="button" tabIndex={tabIndex} className="message__quote" title="Go to the original message" onClick={onSeek}>{words}</button>
    : <p className="message__quote">{words}</p>;
}
