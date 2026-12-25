import { createRef } from 'react';
import { act, fireEvent, render, screen, within } from '@testing-library/react';

import { CHAT_MAX_TEXT_CHARACTERS } from '@/lib/chat/chat-channel';
import { ChatLog } from '@/lib/chat/chat-log';
import { stubWindow } from '@/testing/window';
import { press } from '@/testing/press';

import { RoomChat } from './room-chat';

const field = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Message the room' });
const send = () => screen.getByRole('button', { name: 'Send' });
const list = () => screen.getByRole('log', { name: 'Room chat' });
const write = (text: string) => fireEvent.change(field(), { target: { value: text } });
/** `false` when the page used the key, so the field does not get it. */
const enter = (more = {}) => fireEvent.keyDown(field(), { key: 'Enter', ...more });

function open(onSend: (text: string) => boolean = () => true, touch = false) {
  stubWindow({ width: 1400, touch });
  const log = new ChatLog();
  const sent = vi.fn(onSend);
  render(<RoomChat log={log} onSend={sent} composer={createRef()} />);
  return { log, sent };
}

/** jsdom lays nothing out, so this says how far a long list is scrolled. */
function scrollTo(scrollTop: number) {
  Object.defineProperties(list(), {
    scrollHeight: { configurable: true, value: 1000 }, clientHeight: { configurable: true, value: 200 },
  });
  list().scrollTop = scrollTop;
  fireEvent.scroll(list());
}

describe('the chat of a room', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('sends with Enter, and adds a line with Shift', () => {
    const { sent } = open();
    write('  hello ');
    expect(enter({ shiftKey: true })).toBe(true);
    expect(sent).not.toHaveBeenCalled();
    expect(enter()).toBe(false);
    expect(sent).toHaveBeenCalledExactlyOnceWith('hello');
    expect(field()).toHaveValue('');
  });

  it('adds a line with Return on a touch keyboard, and sends with the button', () => {
    const { sent } = open(undefined, true);
    write('hello');
    expect(enter()).toBe(true);
    expect(sent).not.toHaveBeenCalled();
    fireEvent.click(send());
    expect(sent).toHaveBeenCalledExactlyOnceWith('hello');
  });

  it('leaves a touch keyboard open when Send is pressed, and closed when it was', () => {
    const { sent } = open(undefined, true);
    field().focus();
    write('hello');
    press(send());
    expect(sent).toHaveBeenLastCalledWith('hello');
    expect(field()).toHaveFocus();

    field().blur();
    write('again');
    press(send());
    expect(sent).toHaveBeenLastCalledWith('again');
    expect(document.body).toHaveFocus();
  });

  it('goes back to the field after Send from the keyboard', () => {
    open();
    write('hello');
    send().focus();
    fireEvent.click(send());
    expect(field()).toHaveFocus();
  });

  it('leaves Enter to the input method while text is being composed', () => {
    const { sent } = open();
    write('にほん');
    expect(enter({ isComposing: true })).toBe(true);
    expect(enter({ keyCode: 229 })).toBe(true);
    expect(sent).not.toHaveBeenCalled();
    expect(field()).toHaveValue('にほん');
  });

  it('keeps text that could not be sent, and says so until it changes', () => {
    let up = false;
    const { sent } = open(() => up);
    write('important words');
    enter();
    expect(field()).toHaveValue('important words');
    expect(screen.getByRole('alert')).toHaveTextContent('Not sent. Try again in a moment.');

    write('important words.');
    expect(screen.queryByRole('alert')).toBeNull();
    up = true;
    enter();
    expect(sent).toHaveBeenLastCalledWith('important words.');
    expect(field()).toHaveValue('');
  });

  it('says that a text is too long before it is sent, and keeps all of it', () => {
    const { sent } = open();
    const long = 'x'.repeat(CHAT_MAX_TEXT_CHARACTERS + 1);
    write(long);
    expect(screen.getByRole('alert')).toHaveTextContent('Too long to send');
    expect(screen.queryByRole('button', { name: 'Send' })).toBeNull();
    enter();
    expect(sent).not.toHaveBeenCalled();
    expect(field()).toHaveValue(long);
  });

  it('keeps a reader further up where they are, and counts what is new below', () => {
    const { log } = open();
    act(() => { log.addMessage('June', 'first'); });
    expect(screen.queryByRole('button', { name: /Jump to latest/u })).toBeNull();
    scrollTo(100);
    act(() => { log.addMessage('June', 'second'); log.addMessage('June', 'third'); });
    expect(list().scrollTop).toBe(100);

    const jump = screen.getByRole('button', { name: /Jump to latest/u });
    expect(within(jump).getByText('2')).toBeInTheDocument();
    fireEvent.click(jump);
    expect(list().scrollTop).toBe(1000);
    expect(list()).toHaveFocus();
    expect(screen.queryByRole('button', { name: /Jump to latest/u })).toBeNull();
  });
});
