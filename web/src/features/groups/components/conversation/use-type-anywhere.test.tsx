import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useRef } from 'react';
import { settled } from '@/testing/app';
import { GroupsContext } from '../../session/groups-context';
import type { GroupsSession } from '../../session/groups-session';
import { useTypeAnywhere } from './use-type-anywhere';

function Page({ searching }: { searching: boolean }) {
  const box = useRef<HTMLTextAreaElement>(null);
  useTypeAnywhere(box);
  return <>
    <button type="button">general</button>
    {searching && <input aria-label="Search" />}
    <div popover="manual"><button type="button">Copy text</button></div>
    <textarea ref={box} aria-label="Message" />
  </>;
}

function open(call?: { kind: string; pushToTalk?: boolean }) {
  const media = { getSnapshot: () => call ? { snapshot: call } : null };
  const session = { media } as unknown as GroupsSession;
  const page = (searching: boolean) => <GroupsContext.Provider value={session}><Page searching={searching} /></GroupsContext.Provider>;
  const { rerender } = render(page(true));
  return { closeSearch: () => rerender(page(false)) };
}

/** Whether a key takes the focus from a control to the message box. */
function moves(control: HTMLElement, init: KeyboardEventInit) {
  control.focus();
  fireEvent.keyDown(control, init);
  return document.activeElement === screen.getByRole('textbox', { name: 'Message' });
}

it('takes text to the message box from any control, and leaves everything else where it is', () => {
  open();
  const row = screen.getByRole('button', { name: 'general' });
  expect(moves(row, { key: 'h' })).toBe(true);
  expect(moves(row, { key: '?', shiftKey: true })).toBe(true);
  expect(moves(row, { key: 'v', code: 'KeyV' })).toBe(true);
  // These press the control, move around, or belong to the browser.
  for (const key of [' ', 'Enter', 'Tab', 'ArrowDown', 'F5']) expect(moves(row, { key })).toBe(false);
  expect(moves(row, { key: 'c', ctrlKey: true })).toBe(false);
  expect(moves(row, { key: 'c', metaKey: true })).toBe(false);
  expect(moves(row, { key: 'd', altKey: true })).toBe(false);
  // A letter in a menu looks for a row, and in a field it is text.
  expect(moves(screen.getByText('Copy text'), { key: 'e' })).toBe(false);
  expect(moves(screen.getByRole('textbox', { name: 'Search' }), { key: 'e' })).toBe(false);
});

it('takes a character that AltGr writes', () => {
  open();
  expect(moves(screen.getByRole('button', { name: 'general' }), { key: '@', ctrlKey: true, altKey: true, modifierAltGraph: true })).toBe(true);
});

describe('when a field goes away', () => {
  const start = async (...keys: string[]) => {
    vi.useFakeTimers();
    onTestFinished(() => { vi.useRealTimers(); });
    const { closeSearch } = open();
    for (const key of keys) fireEvent.keyDown(screen.getByRole('textbox', { name: 'Search' }), { key });
    // Someone looks at what they found.
    vi.advanceTimersByTime(5_000);
    closeSearch();
    await settled();
    const types = (key: string) => moves(screen.getByRole('button', { name: 'general' }), { key });
    return { types, wait: (ms: number) => vi.advanceTimersByTime(ms) };
  };

  it('takes the rest of the word for nothing, and what comes after a pause for a message', async () => {
    const { types, wait } = await start('r', 'o', 'c', 'Backspace');
    for (const key of 'ket') {
      wait(900);
      expect(types(key)).toBe(false);
    }
    wait(1_000);
    expect(types('h')).toBe(true);
  });

  it('listens at once to someone who closed it, with a key or a press', async () => {
    expect((await start('r', 'Enter')).types('h')).toBe(true);
    cleanup();
    const { types } = await start('r');
    fireEvent.pointerDown(document.body);
    expect(types('h')).toBe(true);
  });
});

it('leaves the key that opens the microphone alone while push to talk is on', () => {
  open({ kind: 'connected', pushToTalk: true });
  const row = screen.getByRole('button', { name: 'general' });
  expect(moves(row, { key: 'v', code: 'KeyV' })).toBe(false);
  expect(moves(row, { key: 'h', code: 'KeyH' })).toBe(true);
});
