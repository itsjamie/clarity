import { act, fireEvent, render, screen } from '@testing-library/react';
import { useMemo } from 'react';
import { popupOrigins } from '@/components/ui/open-popups';
import { settled } from '@/testing/app';
import { message } from '@/testing/groups-server';
import { layMessages } from '@/testing/message-list';
import type { Read } from '../../session/channel-machine';
import { GroupsContext } from '../../session/groups-context';
import { GroupsSession } from '../../session/groups-session';
import { useReading } from './use-reading';

const at = { groupId: 'g', channelId: 't' };
const latest: Read = { type: 'history', ...at };
const ids = (from: number, to: number) => Array.from({ length: to - from }, (_, index) => 'm' + (from + index));

/** What the history holds. */
interface Shown { page: string[]; query: Read; hasOlder?: boolean; next?: { kind: 'none' } | { kind: 'loading'; query: Read } }

const none = { kind: 'none' } as const;

/** What someone is busy with in one of the messages. A card lies beside the list. */
interface Busy { editing?: string; reacting?: string; menu?: string; card?: string }

function Harness({ page, query, hasOlder = false, next = none, editing, reacting, menu, card }: Shown & Busy) {
  const messages = useMemo(() => page.map(id => message(id)), [page]);
  const shown = useMemo(() => ({ type: 'messages' as const, ...at, messages, hasOlder }), [hasOlder, messages]);
  const { scroller, note, atEnd, toEnd, show } = useReading(at, { query, page: shown, next });
  return <>
    <div className="history__scroll" ref={scroller} onScroll={note}><div>
      {page.map(id => <div key={id} data-message={id}>
        {id === editing && <form><input aria-label="Edit message" /></form>}
        {id === reacting && <div className="ui-popup" data-docked><input aria-label="Search emoji" /></div>}
        {id === menu && <div className="ui-popup" />}
      </div>)}
    </div></div>
    {card && <div className="ui-popup" ref={node => { if (node) popupOrigins.set(node, document.querySelector('[data-message="' + card + '"]')); }} />}
    <output>{atEnd ? 'at the end' : 'further up'}</output>
    <button type="button" onClick={toEnd}>Jump to latest</button>
    <button type="button" onClick={() => show('m2')}>Go to m2</button>
  </>;
}

let measure: () => void;
/** The list, and what changes it: other messages, another size, the reader. */
function open(page = ids(0, 10), session = new GroupsSession(), more: Busy = {}) {
  const sizes = layMessages();
  const wrap = (messages: string[], query: Read = latest, state: Partial<Shown & Busy> = {}) =>
    <GroupsContext.Provider value={session}><Harness page={messages} query={query} {...state} {...more} /></GroupsContext.Provider>;
  const app = render(wrap(page));
  const list = app.container.querySelector<HTMLElement>('.history__scroll')!;
  return {
    list, session, close: app.unmount,
    show: (messages: string[], query?: Read, state?: Partial<Shown & Busy>) => app.rerender(wrap(messages, query, state)),
    scroll: (top: number) => {
      list.scrollTop = top;
      fireEvent.scroll(list);
    },
    resize: (change: Partial<typeof sizes>) => act(() => {
      Object.assign(sizes, change);
      measure();
    }),
  };
}
const says = () => screen.getByRole('status').textContent;

beforeEach(() => {
  const observers = new Set<() => void>();
  measure = () => observers.forEach(observer => observer());
  vi.stubGlobal('ResizeObserver', class {
    constructor(private readonly changed: () => void) {}
    observe() { observers.add(this.changed); }
    disconnect() { observers.delete(this.changed); }
  });
});
afterEach(() => vi.unstubAllGlobals());

it('follows the newest message while the reader is at the end', () => {
  const { list, show, resize } = open();
  expect(list.scrollTop).toBe(700);
  show(ids(0, 12));
  expect(list.scrollTop).toBe(900);
  // A keyboard opens.
  resize({ view: 100 });
  expect(list.scrollTop).toBe(1100);
  expect(says()).toBe('at the end');
});

it('keeps the same message in place while the page moves on and everything around it changes size', () => {
  const { list, show, scroll, resize } = open();
  scroll(350);
  expect(says()).toBe('further up');
  show(ids(0, 14));
  expect(list.scrollTop).toBe(350);
  // The first two messages leave the page.
  show(ids(2, 16));
  expect(list.scrollTop).toBe(150);
  resize({ row: 200 });
  expect(list.scrollTop).toBe(250);
  // Now the message itself leaves, so the closest one takes its place.
  show(ids(8, 20));
  expect(list.scrollTop).toBe(0);
  fireEvent.click(screen.getByText('Jump to latest'));
  expect(says()).toBe('at the end');
});

it('goes on at the next message when the first one on screen is deleted', () => {
  const { list, show, scroll } = open();
  scroll(350);
  show(ids(0, 10).filter(id => id !== 'm3'));
  expect(list.scrollTop).toBe(250);
  expect(says()).toBe('further up');
});

describe('while something is open for a message', () => {
  it.each(['menu', 'card'])('leaves that message where it is under the %s, and goes to the newest after that', async kind => {
    const { list, show, resize } = open();
    show(ids(0, 10), latest, { [kind]: 'm8' });
    await settled();
    show(ids(0, 12), latest, { [kind]: 'm8' });
    expect(list.scrollTop).toBe(700);
    // What stands above it grows too.
    resize({ row: 130 });
    expect(list.scrollTop).toBe(940);
    expect(says()).toBe('at the end');
    show(ids(0, 12));
    await settled();
    expect(list.scrollTop).toBe(1260);
  });

  it('stays with someone who scrolled meanwhile', async () => {
    const { list, show, scroll } = open();
    show(ids(0, 10), latest, { menu: 'm8' });
    await settled();
    scroll(650);
    show(ids(0, 12), latest, { menu: 'm8' });
    show(ids(0, 12));
    await settled();
    expect(list.scrollTop).toBe(650);
    expect(says()).toBe('further up');
  });

  it('leaves the others where they are when that one is deleted', async () => {
    const { list, show, scroll } = open();
    scroll(350);
    show(ids(0, 10), latest, { menu: 'm5' });
    await settled();
    show(ids(0, 10).filter(id => id !== 'm5'));
    await settled();
    expect(list.scrollTop).toBe(350);
  });
});

it('does not take the late event of its own scrolling for the reader', () => {
  const { list, resize } = open();
  // A picture opens right after the messages arrived, before the event.
  resize({ row: 130 });
  expect(list.scrollTop).toBe(1000);
  fireEvent.scroll(list);
  expect(says()).toBe('at the end');
});

it('goes along with a reader when the page changes before the browser tells about the scrolling', () => {
  const { list, show, resize } = open();
  list.scrollTop = 350;
  show(ids(0, 12));
  expect(list.scrollTop).toBe(350);
  expect(says()).toBe('further up');
  // The first two messages leave the page.
  list.scrollTop = 420;
  show(ids(2, 14));
  expect(list.scrollTop).toBe(220);
  // A list that gets shorter ends sooner. Nobody scrolled.
  fireEvent.click(screen.getByText('Jump to latest'));
  show(ids(2, 10));
  show(ids(2, 14));
  expect(list.scrollTop).toBe(900);
  resize({ view: 600 });
  resize({ view: 300 });
  expect(list.scrollTop).toBe(900);
  expect(says()).toBe('at the end');
});

it('starts again where someone left the history, but not a search', () => {
  const first = open();
  first.scroll(350);
  first.show(ids(30, 40), { ...at, type: 'searchMessages', query: 'text' });
  expect(first.list.scrollTop).toBe(700);
  first.scroll(100);
  first.close();
  const second = open(ids(0, 10), first.session);
  expect(second.list.scrollTop).toBe(350);
  // At the end there is nothing to remember, so the next visit follows along.
  second.scroll(700);
  second.close();
  expect(open(ids(0, 20), first.session).list.scrollTop).toBe(1700);
});

it('asks for older messages before someone gets to the top, once at a time, and keeps the place', () => {
  const { list, session, show, scroll } = open();
  const older = vi.spyOn(session, 'older').mockReturnValue();
  scroll(250);
  expect(older).not.toHaveBeenCalled();
  show(ids(0, 10), latest, { hasOlder: true });
  expect(older).toHaveBeenCalledTimes(1);
  show(ids(0, 10), latest, { hasOlder: true, next: { kind: 'loading', query: { ...latest, before: 'm0' } } });
  scroll(100);
  expect(older).toHaveBeenCalledTimes(1);
  // Thirty more rows above. The same message stays in its place.
  show([...ids(100, 130), ...ids(0, 10)], latest, { hasOlder: true });
  expect(list.scrollTop).toBe(3100);
  expect(older).toHaveBeenCalledTimes(1);
  scroll(200);
  expect(older).toHaveBeenCalledTimes(2);
});

it('goes to a message and leaves some room above it', () => {
  const { list } = open();
  fireEvent.click(screen.getByText('Go to m2'));
  expect(list.scrollTop).toBe(125);
  expect(says()).toBe('further up');
});

it('tells which messages are on screen once the scrolling rests, and before it goes', () => {
  vi.useFakeTimers();
  const { session, scroll, close } = open();
  const look = vi.spyOn(session, 'look').mockReturnValue();
  scroll(400);
  scroll(150);
  act(() => { vi.advanceTimersByTime(249); });
  expect(look).not.toHaveBeenCalled();
  act(() => { vi.advanceTimersByTime(1); });
  expect(look.mock.calls).toEqual([[at, { first: 'm1', last: 'm4' }]]);
  scroll(400);
  close();
  expect(look).toHaveBeenLastCalledWith(at, { first: 'm4', last: 'm7' });
  vi.useRealTimers();
});

it('keeps the message that is being edited in view when a keyboard takes half of the screen', () => {
  const { list, scroll, resize } = open(ids(0, 10), undefined, { editing: 'm5' });
  scroll(300);
  screen.getByLabelText('Edit message').focus();
  resize({ view: 150 });
  // Its last line stands above the button that leads to the end.
  expect(list.scrollTop).toBe(498);
});

it('keeps the message that someone picks a reaction for in view when the panel takes half of a phone', () => {
  const { list, scroll, resize } = open(ids(0, 10), undefined, { reacting: 'm7' });
  // At the end, where the list stays when it gets shorter.
  scroll(700);
  screen.getByLabelText('Search emoji').focus();
  resize({ view: 150 });
  expect(list.scrollTop).toBe(700);
  // And all of the list is there again when the panel goes.
  resize({ view: 300 });
  expect(says()).toBe('at the end');
});
