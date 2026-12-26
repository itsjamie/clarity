import { ChatLog } from '@/lib/chat/chat-log';
import {
  RESTING_PANEL,
  roomPanelTransition,
  shownTab,
  unreadMessages,
  type PanelPlace,
  type RoomPanelEvent,
  type RoomPanelState,
} from './room-panel-machine';

const run = (panel: RoomPanelState, ...events: RoomPanelEvent[]) => events.reduce(roomPanelTransition, panel);
const own: PanelPlace[] = ['beside', 'below'];
const covering: PanelPlace[] = ['drawer', 'card'];

describe('room panel', () => {
  it.each(own)('shows the chat %s the stage until someone closes it', (place) => {
    expect(shownTab(RESTING_PANEL, place)).toBe('chat');
    const closed = run(RESTING_PANEL, { kind: 'close', place });
    expect(shownTab(closed, place)).toBeNull();
    expect(shownTab(run(closed, { kind: 'moved' }), place)).toBeNull();
    expect(shownTab(run(closed, { kind: 'toggle', tab: 'chat', place }), place)).toBe('chat');
  });

  it.each(covering)('leaves the stage free as a %s until someone opens it', (place) => {
    expect(shownTab(RESTING_PANEL, place)).toBeNull();
    const toggle = { kind: 'toggle', tab: 'chat', place } as const;
    expect(shownTab(run(RESTING_PANEL, toggle), place)).toBe('chat');
    expect(shownTab(run(RESTING_PANEL, toggle, toggle), place)).toBeNull();
    expect(shownTab(run(RESTING_PANEL, toggle, { kind: 'close', place }), place)).toBeNull();
  });

  it('shows the asked for tab before it closes', () => {
    const people = run(RESTING_PANEL, { kind: 'select', tab: 'people' });
    expect(shownTab(people, 'beside')).toBe('people');
    const chat = run(people, { kind: 'toggle', tab: 'chat', place: 'beside' });
    expect(shownTab(chat, 'beside')).toBe('chat');
    expect(shownTab(run(chat, { kind: 'toggle', tab: 'chat', place: 'beside' }), 'beside')).toBeNull();
  });

  it('does not stay over the stage when the layout changes', () => {
    const drawer = run(RESTING_PANEL, { kind: 'toggle', tab: 'chat', place: 'drawer' });
    expect(shownTab(run(drawer, { kind: 'moved' }), 'card')).toBeNull();
    expect(shownTab(run(drawer, { kind: 'moved' }), 'beside')).toBe('chat');
    expect(run(RESTING_PANEL, { kind: 'moved' })).toBe(RESTING_PANEL);
  });

  it('counts messages from others until the chat has shown them', () => {
    const log = new ChatLog();
    log.addSystem('Sharing started');
    log.addMessage('Me', 'Hello', true);
    log.addMessage('June', 'Hi');
    const { entries } = log.getSnapshot();
    const displayed = { kind: 'displayed', through: 3, place: 'beside' } as const;
    const stats = run(RESTING_PANEL, { kind: 'select', tab: 'stats' });
    expect(run(stats, displayed)).toBe(stats);
    expect(run(RESTING_PANEL, { ...displayed, place: 'drawer' })).toBe(RESTING_PANEL);
    expect(unreadMessages(entries, stats.read)).toBe(1);
    const read = run(RESTING_PANEL, displayed);
    expect(unreadMessages(entries, read.read)).toBe(0);
    expect(run(read, { ...displayed, through: 2 })).toBe(read);
    expect(run(read, { kind: 'close', place: 'beside' }, { kind: 'moved' }).read).toBe(3);
  });
});
