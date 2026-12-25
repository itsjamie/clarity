import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { popupOrigins } from '@/components/ui/open-popups';
import { onLatest, type ChannelState, type Conversation, type Read } from '../../session/channel-machine';
import { useGroupsSession } from '../../session/groups-context';
import type { Position } from '../../session/groups-session';
import type { Sight } from '../../session/readings';

type Page = Extract<ChannelState, { kind: 'page' }>;

/** Scrolling settles this long before the server hears what is on screen. */
const STILL = 250;

/** Room for the button that lies over the last lines of the view. */
const JUMP = 48;

/** The part of the view that a page goes on by. The rest shows where it was. */
const PAGE = 0.85;

/** Keeps the place in a history while messages arrive, older ones come in above
 * them, the window changes and a keyboard opens. A page of its own query starts
 * at its end, because reading goes on from there. Only the history continues
 * where someone left it, and not a search. Older messages are read before
 * someone gets to them.
 * The place is taken while scrolling: a list that is about to go has no sizes.
 * What someone is busy with stays in view: a message that they edit, or that
 * they pick a reaction for, when a keyboard or a panel takes half of a phone.
 * A message with something open beside it stays where it is, or another emoji
 * would come under the pointer. The end is followed again after that. */
export function useReading(at: Conversation, { query, page, next }: Pick<Page, 'query' | 'page' | 'next'>) {
  const session = useGroupsSession();
  const scroller = useRef<HTMLDivElement>(null);
  /** What stays where it is, the most important first. The next one takes over
   * from a message that is deleted. */
  const place = useRef<{ query?: Read; end?: boolean; positions?: Position[] }>({});
  /** How far the list was scrolled when its place was last taken. */
  const top = useRef(-1);
  const sight = useRef<{ seen?: Sight; timer?: number }>({});
  const [atEnd, setAtEnd] = useState(true);
  const [nearTop, setNearTop] = useState(false);

  /** Tells which messages are on screen. */
  const tell = useCallback(() => {
    window.clearTimeout(sight.current.timer);
    sight.current.timer = undefined;
    session.look(at, sight.current.seen);
  }, [at, session]);

  const take = useCallback(() => {
    const list = scroller.current;
    if (!list?.clientHeight) return;
    top.current = list.scrollTop;
    const end = isAtEnd(list);
    const all = rows(list);
    const visible = all.slice(reaching(list, all, 0), reaching(list, all, list.clientHeight) + 1);
    const held = underPopup(list);
    const positions = (held ? [held, ...visible] : visible).map(row => ({ messageId: row.dataset.message!, offset: topIn(list, row) }));
    place.current = { query, end, positions };
    if (onLatest(query)) session.remember(at, end ? undefined : positions[0]);
    setAtEnd(end);
    setNearTop(isNearTop(list));
    const last = visible.at(-1) ?? all.at(-1);
    const seen = last && { first: (visible[0] ?? last).dataset.message!, last: last.dataset.message! };
    if (seen?.first === sight.current.seen?.first && seen?.last === sight.current.seen?.last && !sight.current.timer) return;
    window.clearTimeout(sight.current.timer);
    sight.current = { seen, timer: window.setTimeout(tell, STILL) };
  }, [at, query, session, tell]);

  // The event of our own scrolling comes a moment later. By then a picture may
  // have opened, and the reader did not move away from the end.
  const note = useCallback(() => { if (scroller.current?.scrollTop !== top.current) take(); }, [take]);

  const settle = useCallback(() => {
    const list = scroller.current;
    if (!list?.clientHeight) return;
    const { end, positions } = place.current;
    // The reader may have scrolled since, before the browser tells. A list that
    // became shorter also moves, but only as far as its new end.
    const moved = top.current < 0 || isAtEnd(list) ? 0 : list.scrollTop - top.current;
    const follow = end && !moved;
    const held = !!underPopup(list);
    if (!positions?.length || (follow && !held)) list.scrollTop = list.scrollHeight;
    else {
      const all = new Map(rows(list).map(row => [row.dataset.message, row]));
      const kept = positions.find(({ messageId }) => all.has(messageId));
      // The page moved past all of them. The oldest one left is the closest.
      list.scrollTop = kept ? list.scrollTop + topIn(list, all.get(kept.messageId)!) - kept.offset + moved : 0;
    }
    if (held && follow) {
      top.current = list.scrollTop;
      return;
    }
    showBusy(list);
    take();
  }, [take]);

  useLayoutEffect(() => {
    if (place.current.query !== query) {
      const left = onLatest(query) ? session.position(at) : undefined;
      place.current = { query, positions: left && [left] };
      top.current = -1;
      sight.current.seen = undefined;
    }
    settle();
  }, [at, page, query, session, settle]);

  useEffect(() => {
    // The messages that just came in may have moved the top away already.
    const list = scroller.current;
    if (nearTop && list && isNearTop(list) && page.hasOlder && next.kind === 'none') session.older();
  }, [nearTop, next.kind, page, session]);

  // Another conversation is about to take over, and this one may be kept.
  useLayoutEffect(() => () => { if (sight.current.timer) tell(); }, [tell]);

  useEffect(() => {
    const list = scroller.current;
    if (!list) return;
    const sizes = new ResizeObserver(settle);
    sizes.observe(list);
    for (const content of list.children) sizes.observe(content);
    let held = !!underPopup(list);
    const popups = new MutationObserver(() => {
      const before = held;
      held = !!underPopup(list);
      if (held && !before) take();
      else if (before && !held) settle();
    });
    popups.observe(list.parentElement!, { childList: true, subtree: true });
    return () => {
      sizes.disconnect();
      popups.disconnect();
    };
  }, [settle, take]);

  /** Whether this goes along with new messages. */
  const follows = useCallback(() => !!place.current.end, []);

  /** Goes to the newest message. */
  const toEnd = useCallback(() => {
    place.current = { query };
    settle();
  }, [query, settle]);

  /** Goes to a message of this page, a little below the top. */
  const show = useCallback((messageId: string) => {
    const list = scroller.current;
    if (!list) return;
    place.current = { query, positions: [{ messageId, offset: Math.round(list.clientHeight / 4) }] };
    top.current = -1;
    settle();
  }, [query, settle]);

  /** Goes pages up or down. */
  const turn = useCallback((by: number) => {
    const list = scroller.current;
    if (!list) return;
    list.scrollTop += by * PAGE * list.clientHeight;
    note();
  }, [note]);

  /** What is on screen. */
  const seen = useCallback(() => sight.current.seen, []);

  return { scroller, note, atEnd, follows, toEnd, show, turn, seen };
}

function isAtEnd(list: HTMLElement) {
  return list.scrollHeight - list.scrollTop - list.clientHeight <= 2;
}

/** Less than a screen away from what is not loaded yet. */
function isNearTop(list: HTMLElement) {
  return list.scrollTop < list.clientHeight;
}

function rows(list: HTMLElement) {
  return [...list.querySelectorAll<HTMLElement>('[data-message]')];
}

function topIn(list: HTMLElement, row: HTMLElement) {
  return row.getBoundingClientRect().top - list.getBoundingClientRect().top;
}

/** The message that a menu, a panel or the card of its author is open for. The
 * card lies beside the list. What takes the lower half of a phone does not move
 * with its message. */
function underPopup(list: HTMLElement) {
  const popup = list.parentElement?.querySelector('.ui-popup:not([data-docked])');
  return popup && (popup.closest<HTMLElement>('[data-message]') ?? popupOrigins.get(popup)?.closest<HTMLElement>('[data-message]'));
}

function showBusy(list: HTMLElement) {
  const focused = document.activeElement;
  const busy = focused?.closest<HTMLElement>('form') ?? focused?.closest('[data-docked]')?.closest<HTMLElement>('[data-message]');
  if (!busy || !list.contains(busy)) return;
  const top = topIn(list, busy);
  const hidden = top + busy.offsetHeight + JUMP - list.clientHeight;
  if (top < 0 || hidden > 0) list.scrollTop += top < 0 ? top : Math.min(top, hidden);
}

/** The first row that goes on below a height. There can be hundreds, so this
 * looks at a few of them only. */
function reaching(list: HTMLElement, all: HTMLElement[], height: number) {
  let from = 0;
  let to = all.length;
  while (from < to) {
    const middle = (from + to) >> 1;
    const row = all[middle]!;
    if (topIn(list, row) + row.offsetHeight > height) to = middle;
    else from = middle + 1;
  }
  return from;
}
