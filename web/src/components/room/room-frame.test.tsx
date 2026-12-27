import { useState } from 'react';
import { act, fireEvent, render, screen } from '@testing-library/react';

import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { Popover } from '@/components/ui/popover';
import { ChatLog } from '@/lib/chat/chat-log';
import { stubWindow } from '@/testing/window';
import { press } from '@/testing/press';

import { RoomChat } from './room-chat';
import { RoomFrame } from './room-frame';
import { useRoomView } from './use-room-view';

const PICTURE = { width: 1280, height: 720 };

function Room({ log, inside = true, picture = true, pinned = false }: {
  log: ChatLog; inside?: boolean; picture?: boolean; pinned?: boolean;
}) {
  const view = useRoomView({ chat: log, inside, picture });
  const [asking, setAsking] = useState(false);
  return (
    <>
      <RoomFrame
        view={view}
        title="Your room"
        picture={picture ? PICTURE : null}
        actions={<Button onClick={() => setAsking(true)}>Close room</Button>}
        bar={{
          label: 'Sharing controls',
          pinned,
          start: (
            <Popover label="Quality" trigger={(props) => <Button {...props}>Quality</Button>}>
              <input aria-label="Resolution" />
            </Popover>
          ),
          end: picture && <Button onClick={() => setAsking(true)}>Stop sharing</Button>,
        }}
        panel={inside ? {
          chat: <RoomChat log={log} onSend={() => true} composer={view.composer} />,
          people: <button>Someone</button>,
          stats: <p>Numbers</p>,
        } : null}
      >
        <p>The picture</p>
      </RoomFrame>
      {asking && (
        <ConfirmDialog
          title="Stop?"
          body="Really"
          confirm="Stop"
          onConfirm={() => setAsking(false)}
          onCancel={() => setAsking(false)}
        />
      )}
    </>
  );
}

const button = (name: string) => screen.getByRole('button', { name });
const panel = () => screen.queryByRole('complementary', { name: 'Room panel' });
const field = () => screen.getByRole('textbox', { name: 'Message the room' });
const inTheatre = () => screen.queryByRole('banner') === null;
const key = (name: string, on: Element = document.activeElement ?? document.body, more = {}) =>
  fireEvent.keyDown(on, { key: name, ...more });

function open(width: number, props: { picture?: boolean; touch?: boolean } = {}) {
  stubWindow({ width, touch: props.touch });
  const log = new ChatLog();
  const shown = render(<Room log={log} picture={props.picture} />);
  return { log, ...shown };
}

describe('the room frame', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('gives focus back to the Chat button when the panel closes', () => {
    open(1000);
    expect(panel()).toBeNull();
    press(button('Chat'));
    expect(field()).toHaveFocus();
    press(button('Close panel'));
    expect(panel()).toBeNull();
    expect(button('Chat')).toHaveFocus();

    press(button('Chat'));
    key('Escape');
    expect(panel()).toBeNull();
    expect(button('Chat')).toHaveFocus();
  });

  it('gives focus back to the Chat button when the chat over theatre closes', () => {
    open(1400);
    press(button('Theatre'));
    press(button('Chat'));
    expect(field()).toHaveFocus();
    press(button('Close panel'));
    expect(button('Chat')).toHaveFocus();
    expect(inTheatre()).toBe(true);
  });

  it('closes one layer with one Escape: the menu, the panel, then theatre', () => {
    open(1400);
    press(button('Theatre'));
    press(button('Chat'));
    press(button('Quality'));
    expect(screen.getByRole('dialog', { name: 'Quality' })).toBeVisible();

    key('Escape');
    expect(screen.queryByRole('dialog', { name: 'Quality' })).toBeNull();
    expect(button('Quality')).toHaveFocus();
    expect(panel()).not.toBeNull();

    key('Escape');
    expect(panel()).toBeNull();
    expect(inTheatre()).toBe(true);

    key('Escape');
    expect(inTheatre()).toBe(false);
  });

  it('leaves theatre alone when Escape answers a question over it', () => {
    open(1400);
    press(button('Theatre'));
    press(button('Stop sharing'));
    key('Escape');
    expect(screen.queryByRole('dialog', { name: 'Stop?' })).toBeNull();
    expect(inTheatre()).toBe(true);
  });

  it('leaves Escape to the input method while text is being composed', () => {
    open(1000);
    press(button('Chat'));
    key('Escape', field(), { isComposing: true });
    expect(panel()).not.toBeNull();
  });

  it('turns theatre on and off with T, but not while writing', () => {
    open(1400);
    key('t', field());
    expect(inTheatre()).toBe(false);
    key('t', document.body);
    expect(inTheatre()).toBe(true);
    key('T', document.body);
    expect(inTheatre()).toBe(false);
  });

  it('offers theatre only while there is a picture', () => {
    open(1400, { picture: false });
    expect(screen.queryByRole('button', { name: 'Theatre' })).toBeNull();
    key('t', document.body);
    expect(inTheatre()).toBe(false);
  });

  it('keeps focus on the button for theatre as it moves into the bar and back', () => {
    open(1400);
    press(button('Theatre'));
    expect(inTheatre()).toBe(true);
    expect(button('Theatre')).toHaveFocus();
    expect(button('Theatre')).toHaveAttribute('aria-pressed', 'true');
    press(button('Theatre'));
    expect(inTheatre()).toBe(false);
    expect(button('Theatre')).toHaveFocus();
  });

  it('returns to the page when the room is over', () => {
    const { log, rerender } = open(1400);
    press(button('Theatre'));
    press(button('Chat'));
    rerender(<Room log={log} inside={false} picture={false} />);
    expect(inTheatre()).toBe(false);
    expect(panel()).toBeNull();
    expect(screen.getByRole('heading', { name: 'Your room' })).toHaveFocus();
  });

  it('keeps the keyboard in the room when the button that was pressed goes away', () => {
    const { log, rerender } = open(1400);
    button('Stop sharing').focus();
    rerender(<Room log={log} picture={false} />);
    expect(screen.getByRole('heading', { name: 'Your room' })).toHaveFocus();
  });

  it('counts what was said while the chat was out of sight, until it is shown', () => {
    const { log } = open(1000);
    act(() => { log.addMessage('June', 'hello'); });
    expect(button('Chat')).toHaveAccessibleDescription('1 unread');
    press(button('Chat'));
    press(button('Close panel'));
    expect(button('Chat')).not.toHaveAccessibleDescription();
    act(() => { log.addMessage('Rowan', 'my own words', true); });
    expect(button('Chat')).not.toHaveAccessibleDescription();
  });

  it('tells a screen reader what waits in the chat, in theatre too, and nothing about a chat that is open', () => {
    const { log } = open(1000);
    const said = () => screen.getAllByRole('status').map((region) => region.textContent).filter(Boolean);
    act(() => { log.addMessage('June', 'hello'); });
    expect(said()).toEqual(['1 unread in the chat']);
    press(button('Theatre'));
    act(() => { log.addMessage('June', 'are you there?'); });
    expect(said()).toEqual(['2 unread in the chat']);
    press(button('Chat'));
    expect(said()).toEqual([]);
    act(() => { log.addMessage('June', 'ah, there you are'); });
    expect(said()).toEqual([]);
  });

  it('does not open the on-screen keyboard with the chat', () => {
    open(1000, { touch: true });
    press(button('Chat'));
    expect(field()).not.toHaveFocus();
  });

  it('keeps controls available in theatre while a tap places a pointer instead of restoring them', () => {
    vi.useFakeTimers();
    try {
      const { log, rerender, container } = open(390, { touch: true });
      press(button('Theatre'));
      button('Theatre').blur();
      rerender(<Room log={log} pinned />);
      act(() => { vi.advanceTimersByTime(4_000); });
      expect(container.querySelector('.room')).not.toHaveAttribute('data-bar-hidden');
      rerender(<Room log={log} />);
      act(() => { vi.advanceTimersByTime(4_000); });
      expect(container.querySelector('.room')).toHaveAttribute('data-bar-hidden');
    } finally {
      vi.useRealTimers();
    }
  });

  it('can reopen a dismissed chat on a phone after resizing and keeps the draft', () => {
    open(1400, { touch: true });
    fireEvent.change(field(), { target: { value: 'one more thing' } });
    press(button('Chat'));
    expect(panel()).toBeNull();
    vi.stubGlobal('innerWidth', 390);
    fireEvent.resize(window);
    expect(panel()).toBeNull();
    press(button('Chat'));
    expect(field()).toHaveValue('one more thing');
    expect(field()).not.toHaveFocus();
    expect(button('Chat')).toHaveAttribute('aria-pressed', 'true');
    press(button('Chat'));
    expect(panel()).toBeNull();
  });
});
