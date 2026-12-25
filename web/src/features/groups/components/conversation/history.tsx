import { memo, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useReducer, useRef, useState, type RefObject } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { isQuietFocus } from '@/components/ui/focus';
import { Icon } from '@/components/ui/icon';
import { Said, type Say } from '@/components/ui/said';
import { Spinner } from '@/components/ui/spinner';
import type { ChannelMessage, GroupChannel, GroupSnapshot } from '@/generated/protocol';
import { isComposing } from '@/utils/composition';
import { onLatest, type ChannelState, type Conversation } from '../../session/channel-machine';
import { canEdit, type Editor, type Outgoing } from '../../session/drafts-machine';
import { explain } from '../../session/errors';
import { wordsOfFile } from '../../session/file-machine';
import { useGroups, useGroupsSession } from '../../session/groups-context';
import { ConfirmCommand } from '../confirm-command';
import { AuthorCard } from './author-card';
import { cardTransition, noCard, type CardPlace } from './card-machine';
import { excerptOf, jumpTransition, resting, type Goal } from './jump-machine';
import { shown } from './mention-names';
import { Message } from './message';
import { dayLabel, messageRows } from './message-rows';
import { beginsHigher, newFurtherUp, newLineTransition, noLine } from './new-line-machine';
import { OutgoingMessage } from './outgoing';
import { ReadBoundary } from './read-boundary-marker';
import { Trouble } from './trouble';
import { moveBetween, useHistoryKeys } from './use-history-keys';
import { usePeople, type People } from './use-people';
import { useReading } from './use-reading';

type Page = Extract<ChannelState, { kind: 'page' }>;
type MarkRead = Exclude<Page['read'], { kind: 'none' }>['command'];

/** What the message box and its surroundings ask of the editor of a message. */
export interface EditControls {
  /** Edits the last message of your own, or goes on with an open edit. */
  last: () => void;
  /** Goes on with an open edit, wherever its message is. */
  resume: () => void;
}

interface HistoryProps {
  group: GroupSnapshot;
  channel: GroupChannel;
  at: Conversation;
  chat: Page;
  outbox: readonly Outgoing[];
  /** A file is on its way. The message box says so until it is here. */
  uploading: boolean;
  editor: Editor;
  edits: RefObject<EditControls | null>;
  onReply: (message: ChannelMessage) => void;
  /** Goes on writing. */
  onWrite: () => void;
  /** Someone asks for it. Reading to the end does it without a word. */
  onMarkRead: (command: MarkRead) => void;
  /** Goes from a search back to the history. */
  onLeaveSearch: () => void;
  /** Tells whether the very start is on screen, with what it says. */
  onStart: (shown: boolean) => void;
}

/** The messages of a conversation, the newest at the bottom. Typing next to it
 * draws none of it again. */
export const History = memo(function History({ group, channel, at, chat, outbox, uploading, editor, edits, onReply, onWrite, onMarkRead, onLeaveSearch, onStart }: HistoryProps) {
  const session = useGroupsSession();
  const { page, query, read, next } = chat;
  const { messages } = page;
  const archived = group.direct?.state === 'archived';
  const latest = onLatest(query);
  const people = usePeople(group, messages);
  const { scroller, note, atEnd, follows, toEnd, show, turn, seen } = useReading(at, chat);
  const said = useRef<Say>(null);
  const say = useCallback<Say>(words => said.current!(words), []);
  const [touched, touch] = useState<string>();
  /** Whether the focus is in the list. */
  const [within, enter] = useState(false);
  /** Whether the pointer went to a message after the keyboard did. Only one of
   * the two shows the tools of a message. */
  const [pointed, point] = useState(false);
  useHistoryKeys(scroller, turn, seen, touch);
  const line = useNewLine(chat, people.you, follows, show, archived);
  const { jump, seek, stop, lose } = useJump(chat, scroller, show, onLeaveSearch);
  const list = useDeleted(useCallback(() => {
    lose();
    say(DELETED);
  }, [lose, say]));

  const lineAt = latest && line.at;
  const rows = useMemo(() => messageRows(messages, lineAt || undefined), [lineAt, messages]);
  const sending = useMemo(() => latest ? sendingRows(messages, outbox, people.you) : [], [latest, messages, outbox, people.you]);
  const tabStop = rows.some(row => row.message.id === touched) ? touched : messages.at(-1)?.id;
  const unread = channel.unread ?? 0;
  const older = next.kind !== 'none' && next.query.before !== undefined ? next : undefined;
  const noOlder = older?.kind === 'failed' &&
    (latest ? 'Earlier messages' : 'Earlier results') + ' didn’t load. ' + explain(older.query, { kind: 'refused', error: older.error });
  /** For a button that goes away with its press. */
  const goOn = (act: () => void) => () => {
    act();
    onWrite();
  };

  const { reached, clear } = line;
  const reachedEnd = useCallback((command: MarkRead) => {
    reached(command.through);
    void session.send(command);
  }, [reached, session]);

  /** The message whose editor opened just now. */
  const [opened, open] = useState<string>();
  /** Whether someone left the message box for the editor, and goes back there. */
  const fromBox = useRef(false);
  const { names, you } = people;
  const edit = useCallback((original: ChannelMessage) => {
    const { id, body } = original;
    fromBox.current = false;
    open(id);
    session.draft(at, { kind: 'editor', event: { kind: 'edit', original, typed: body === wordsOfFile(original) ? '' : shown(body, names) } });
  }, [at, names, session]);
  const edited = useCallback((id: string, focused: boolean) => {
    open(undefined);
    if (!focused) return;
    if (fromBox.current) onWrite();
    else scroller.current?.querySelector<HTMLElement>('[data-message="' + CSS.escape(id) + '"]')?.focus();
  }, [onWrite, scroller]);
  const resume = () => {
    if (editor.kind !== 'editing') return;
    const field = scroller.current?.querySelector<HTMLElement>('.message-editor textarea');
    if (field) field.focus();
    else {
      // It takes the cursor as soon as it is there.
      open(editor.original.id);
      seek({ kind: 'message', id: editor.original.id }, false);
    }
    fromBox.current = true;
  };
  const giveUp = goOn(() => {
    stop();
    open(undefined);
  });
  useImperativeHandle(edits, () => ({
    resume,
    last() {
      // The one on its way is the last one, and nobody can edit it yet.
      if (!latest || outbox.length > 0) return;
      if (!canEdit(editor)) return resume();
      const last = messages.filter(({ author, revision }) => author === you && revision !== undefined).at(-1);
      if (last) edit(last);
      fromBox.current = true;
    },
  }));

  const [card, tellCard] = useReducer(cardTransition, noCard);
  const showCard = useCallback((place: CardPlace) => {
    // Out of an open card, which goes on a second press.
    place.origin.focus({ preventScroll: true });
    tellCard({ kind: 'press', place });
  }, []);

  // The question goes with its message, and its button does too. Writing goes on.
  const [deleting, askToDelete] = useState<string>();
  const doomed = messages.find(({ id }) => id === deleting);
  const gone = deleting !== undefined && !doomed;
  useEffect(() => {
    if (!gone) return;
    askToDelete(undefined);
    onWrite();
  }, [gone, onWrite]);

  // What you send is always in view. A file does not lead back from a search.
  const out = outbox.length + Number(uploading && latest);
  const sent = useRef(out);
  useLayoutEffect(() => {
    if (out > sent.current) {
      clear();
      toEnd();
      // Tab leads there too.
      touch(undefined);
    }
    sent.current = out;
  }, [clear, out, toEnd]);

  return (
    <div className="history">
      {next.kind === 'failed' && !next.query.before && <Banner tone="error" action={<Button size="sm" onClick={goOn(session.retryRead)}>Try again</Button>}>
        {(next.query.type === 'searchMessages' ? 'The search didn’t work. ' : 'New messages didn’t load. ') + explain(next.query, { kind: 'refused', error: next.error })}
      </Banner>}
      {read.kind === 'manual' && <Banner tone="info" action={<Button size="sm" onClick={goOn(() => {
        clear();
        onMarkRead(read.command);
      })}>Mark as read</Button>}>
        There are unread messages further up.
      </Banner>}
      <p className={latest ? 'sr-only' : 'history__results'} aria-live="polite" aria-atomic="true">
        {query.type === 'searchMessages' && <>
          <span>Results for “<bdi>{query.query}</bdi>”</span>
          <span>{page.hasOlder && 'At least '}{messages.length} {messages.length === 1 ? 'match' : 'matches'}</span>
        </>}
      </p>
      <div className="history__scroll" ref={scroller} onScroll={note}>
        <div className="history__content" data-results={!latest || undefined}>
          {page.hasOlder ? <div className="history__older">
            <Trouble text={noOlder}>
              {/* Seen, it presses itself. It stays while it loads, or Tab would never get past it. */}
              <Button size="sm" variant={noOlder ? 'neutral' : 'ghost'} busy={older?.kind === 'loading'} onClick={noOlder ? session.retryRead : session.older}>
                {noOlder ? 'Try again' : latest ? 'Earlier messages' : 'Earlier results'}</Button>
            </Trouble>
          </div> : latest && <Start group={group} channel={channel} onShown={onStart} />}
          {!latest && messages.length === 0 && <EmptyState icon="search" title="No messages match">
            Try fewer or other words.</EmptyState>}
          <ol ref={list} className="history__list" aria-label="Messages" data-pointed={pointed || undefined} onKeyDown={event => {
            if (isComposing(event.nativeEvent)) return;
            point(false);
            if (event.key !== 'Escape') return moveBetween(event);
            event.stopPropagation();
            onWrite();
          }} onBlur={({ currentTarget, relatedTarget }) => enter(currentTarget.contains(relatedTarget))} onFocus={({ target }) => {
            enter(true);
            touch(target.closest<HTMLElement>('[data-message]')?.dataset.message);
            if (target.matches(':focus-visible') && !isQuietFocus()) point(false);
          }} onPointerMove={({ target, pointerType }) => {
            if (pointerType !== 'touch') point(!!(target as Element).closest('[data-message]'));
          }} onPointerLeave={() => point(false)}>
            {rows.map(({ message, sent, newDay, firstNew, grouped }) => {
              const { id } = message;
              return <li key={id}>
                {(newDay || firstNew) && <div className="history__break">
                  {newDay && <div className="history__day">{dayLabel(sent!)}</div>}
                  {firstNew && <NewMark id={id} atEnd={atEnd} onSight={line.sight} />}
                </div>}
                <Message at={at} message={message} grouped={grouped} people={people} stop={id !== tabStop ? 'none' : within ? 'controls' : 'message'} found={jump.kind === 'found' && jump.id === id}
                  editor={(editor.kind === 'editing' || editor.kind === 'saving') && editor.original.id === id ? editor : undefined} opened={opened === id} editable={canEdit(editor)}
                  term={!latest && query.type === 'searchMessages' ? query.query : undefined} onReply={onReply} onEdit={edit} onEdited={edited} onCard={showCard} onDelete={askToDelete} onSeek={seek} onSay={say} />
              </li>;
            })}
            {sending.map(({ item, reply, grouped, newDay }) => <li key={item.post.nonce}>
              {newDay && <div className="history__break"><div className="history__day">{dayLabel(new Date())}</div></div>}
              <OutgoingMessage at={at} item={item} reply={reply} grouped={grouped} people={people} onDecided={onWrite} />
            </li>)}
          </ol>
          {read.kind === 'available' && !line.higher && <ReadBoundary command={read.command} send={reachedEnd} />}
        </div>
      </div>
      {line.above && <Button className="history__jump history__jump--up" size="sm" iconEnd="arrow-up" aria-label={line.above + ', go to the first'}
        onClick={event => seek({ kind: 'message', id: line.at! }, event.detail === 0)}>{line.above}</Button>}
      {jump.kind === 'seeking' ? <p className="history__jump history__seeking" role="status"><Spinner /> Looking for the message…
        <Button size="sm" variant="ghost" onClick={giveUp}>Stop</Button></p>
        : jump.kind === 'missing' ? <p className="history__jump history__seeking" role="status">That message couldn’t be found.
          <Button size="sm" variant="ghost" onClick={giveUp}>OK</Button></p>
        : jump.kind === 'deleted' ? <p className="history__jump history__seeking">{DELETED}</p>
          : !atEnd && latest && <Button className="history__jump" size="sm" iconEnd="arrow-down" onClick={goOn(toEnd)}>
            Jump to latest{unread > 0 && ', ' + (unread > 99 ? '99+' : unread) + ' new'}</Button>}
      <NewMessages people={people} chat={chat} />
      <Said ref={said} />
      <AuthorCard group={group} card={card} onClose={() => tellCard({ kind: 'close' })} />
      {doomed?.revision !== undefined && <ConfirmCommand title="Delete this message?" confirm="Delete message"
        body={people.direct ? 'It disappears for you both.' : 'It disappears for everyone in the channel.'}
        command={{ type: 'deleteMessage', ...at, messageId: doomed.id, revision: doomed.revision }} onClose={() => askToDelete(undefined)} />}
    </div>
  );
});

/** The line above the first new message, and what moves it. Someone who opens
 * the conversation or comes back online starts reading there. When it begins
 * further up than the page goes, they start at the end, and find a way up to it. */
function useNewLine({ page, query, next }: Page, you: string, follows: () => boolean, show: (id: string) => void, archived: boolean) {
  const session = useGroupsSession();
  const [line, tell] = useReducer(newLineTransition, noLine);
  const { messages, hasOlder } = page;
  const latest = onLatest(query) && !archived;
  /** What was here before: whether it was catching up, and with which page. */
  const before = useRef<{ catching: boolean; page?: object }>({ catching: true });
  useLayoutEffect(() => {
    const { catching, page: last } = before.current;
    before.current = { catching: next.kind === 'loading' && next.query.before === undefined, page };
    if (!latest || last === page) return;
    // What came while nobody was here is new, however short the look away was.
    const watched = !catching && follows() && document.visibilityState === 'visible' && document.hasFocus();
    tell({ kind: 'page', messages, watched });
    const first = messages.findIndex(message => message.unread);
    // With more of them further up, nobody knows where they begin.
    if (catching && follows() && (first > 0 || (first === 0 && !hasOlder))) show(messages[first]!.id);
  }, [follows, hasOlder, latest, messages, next, page, show]);
  const higher = latest && next.kind !== 'failed' && beginsHigher(line, page, you);
  const count = latest && !higher ? newFurtherUp(line, messages, you) : 0;
  useEffect(() => { if (higher && next.kind === 'none') session.older(); }, [higher, next.kind, page, session]);
  return {
    at: line.kind === 'none' ? undefined : line.id,
    /** Still looking for where it belongs. */
    higher,
    /** What someone misses who has not seen the line. */
    above: count === 1 ? '1 new message' : count > 1 ? count + ' new messages' : undefined,
    sight: useCallback((id: string, sight: 'above' | 'seen') => tell({ kind: 'sight', id, sight }), []),
    reached: useCallback((through: string) => tell({ kind: 'reached', through }), []),
    clear: useCallback(() => tell({ kind: 'clear' }), []),
  };
}

/** The line itself. It tells whether it came on screen. */
function NewMark({ id, atEnd, onSight }: { id: string; atEnd: boolean; onSight: (id: string, sight: 'above' | 'seen') => void }) {
  const mark = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const node = mark.current!;
    const observer = new IntersectionObserver(entries => {
      const { isIntersecting, boundingClientRect, rootBounds } = entries.at(-1)!;
      if (isIntersecting) onSight(id, 'seen');
      else if (rootBounds && boundingClientRect.top < rootBounds.top) onSight(id, 'above');
    }, { root: node.closest('.history__scroll') });
    observer.observe(node);
    return () => observer.disconnect();
    // A jump to the end can go past it, and only a new observer tells.
  }, [atEnd, id, onSight]);
  return <div ref={mark} className="history__new" role="separator" aria-label="New messages"><span aria-hidden="true">New</span></div>;
}

const DELETED = 'That message was deleted.';

/** Hears of a message that goes away while something is open for it, such as
 * the search for a reaction. Give what it returns to the list. One that leaves at
 * the top may only be too old for the page, and after a search all of them go. */
function useDeleted(onDeleted: () => void) {
  const list = useRef<HTMLOListElement>(null);
  useEffect(() => {
    const observer = new MutationObserver(records => {
      if (records.some(({ previousSibling, removedNodes }) => previousSibling?.isConnected
        && [...removedNodes].some(node => (node as Element).querySelector('.ui-popup')))) onDeleted();
    });
    observer.observe(list.current!, { childList: true });
    return () => observer.disconnect();
  }, [onDeleted]);
  return list;
}

/** Takes someone to a message, however far up it is. */
function useJump({ page, query, next }: Page, scroller: RefObject<HTMLElement | null>, show: (id: string) => void, onLeaveSearch: () => void) {
  const session = useGroupsSession();
  const [jump, tell] = useReducer(jumpTransition, resting);
  const takesFocus = useRef(false);
  const latest = onLatest(query);
  const { messages, hasOlder } = page;
  const failed = next.kind === 'failed';
  const seeking = jump.kind === 'seeking';
  const found = jump.kind === 'found' ? jump.id : undefined;
  const deleted = jump.kind === 'deleted';

  useLayoutEffect(() => {
    if (seeking && latest) tell({ kind: 'loaded', loaded: { messages, hasOlder, failed } });
  }, [failed, hasOlder, latest, messages, seeking]);
  useEffect(() => {
    if (seeking && latest && hasOlder && next.kind === 'none') session.older();
  }, [hasOlder, latest, messages, next.kind, seeking, session]);
  useLayoutEffect(() => {
    if (!found) return;
    show(found);
    if (takesFocus.current) scroller.current?.querySelector<HTMLElement>('[data-message="' + CSS.escape(found) + '"]')?.focus({ preventScroll: true });
    const timer = window.setTimeout(() => tell({ kind: 'rest' }), 2_000);
    return () => window.clearTimeout(timer);
  }, [found, scroller, show]);
  useEffect(() => {
    if (!deleted) return;
    const timer = window.setTimeout(() => tell({ kind: 'rest' }), 5_000);
    return () => window.clearTimeout(timer);
  }, [deleted]);

  const seek = useCallback((goal: Goal, focus: boolean) => {
    takesFocus.current = focus;
    tell({ kind: 'seek', goal });
    if (!latest) onLeaveSearch();
  }, [latest, onLeaveSearch]);
  return { jump, seek, stop: useCallback(() => tell({ kind: 'rest' }), []), lose: useCallback(() => tell({ kind: 'deleted' }), []) };
}

/** Messages on their way, with their place below the ones that arrived. */
function sendingRows(messages: readonly ChannelMessage[], outbox: readonly Outgoing[], author: string) {
  const last = messages.at(-1);
  const waiting = outbox.map(({ post, at, reply }): ChannelMessage => ({
    // The clock of this device may be behind the one of the server.
    id: post.nonce, author, body: post.body, sentAt: Math.max(at, last?.sentAt ?? 0),
    ...(reply.kind === 'replying' && { reply: { kind: 'visible', author: reply.original.author, excerpt: excerptOf(reply.original.body) } }),
  }));
  const rows = messageRows(last ? [last, ...waiting] : waiting).slice(last ? 1 : 0);
  return outbox.map((item, index) => ({ item, reply: rows[index]!.message.reply, grouped: rows[index]!.grouped, newDay: rows[index]!.newDay }));
}

/** The very top of a conversation, and who can read it. */
function Start({ group, channel, onShown }: { group: GroupSnapshot; channel: GroupChannel; onShown: (shown: boolean) => void }) {
  const { nameOf } = useGroups();
  const words = useRef<HTMLParagraphElement>(null);
  const archived = group.direct?.state === 'archived';
  useEffect(() => {
    const node = words.current;
    if (!node) return;
    const observer = new IntersectionObserver(entries => onShown(entries.at(-1)!.isIntersecting), { threshold: 1 });
    observer.observe(node);
    return () => {
      observer.disconnect();
      onShown(false);
    };
  }, [archived, onShown]);
  if (archived) return null;
  return <div className="history__start">
    <h2>{group.direct ? <>This is the start of your messages with <bdi>{nameOf(group.direct.peer)}</bdi>.</> : <>This is the start of <bdi>#{channel.name}</bdi>.</>}</h2>
    <p ref={words} className="quiet"><Icon name="info" size={14} /> {group.direct
      ? 'Messages are saved on your server. You both, and whoever runs the server, can read them.'
      : 'Messages are saved on your server. Current and future members, and whoever runs the server, can read them.'}</p>
  </div>;
}

/** Reads out what others write while this page is open. Going to another page
 * says nothing. Words that someone changed or deleted do not stay here either. */
function NewMessages({ people, chat }: { people: People; chat: Page }) {
  const [said, say] = useState<{ news: ChannelMessage[]; text: string }>();
  const { query, page: { messages } } = chat;
  const last = useRef<{ query: Page['query']; id?: string }>({ query, id: messages.at(-1)?.id });
  useEffect(() => {
    const before = last.current;
    last.current = { query, id: messages.at(-1)?.id };
    const known = before.query === query ? messages.findIndex(message => message.id === before.id) : -1;
    const news = known < 0 ? [] : messages.slice(known + 1).filter(message => message.author !== people.you);
    say(said => news.length > 0 ? { news, text: news.length > 3 ? news.length + ' new messages'
      : news.map(message => people.find(message.author).name + ': ' + people.read(message.body)).join('\n') }
      : said?.news.every(({ id, body }) => messages.some(message => message.id === id && message.body === body)) ? said : undefined);
  }, [messages, people, query]);
  return <div className="sr-only" role="status">{said && <p key={said.news.at(-1)!.id}>{said.text}</p>}</div>;
}
