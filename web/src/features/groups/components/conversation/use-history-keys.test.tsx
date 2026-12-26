import { act, fireEvent, screen } from '@testing-library/react';
import { article, openGroups } from '@/testing/app';
import { group, message, stubServer, text } from '@/testing/groups-server';
import { layMessages } from '@/testing/message-list';
import { press } from '@/testing/press';

beforeEach(stubServer);
afterEach(() => vi.unstubAllGlobals());

const box = () => screen.getByRole('textbox', { name: 'Message #general' });
const list = () => document.querySelector('.history__scroll')!;
const key = (name: string, init?: KeyboardEventInit) => fireEvent.keyDown(document.activeElement!, { key: name, ...init });

/** Thirty messages, three of them in view, and the cursor in the message box. */
async function open() {
  layMessages();
  const { socket } = await openGroups(group({ channels: [text('t', 'general')] }));
  socket.page(Array.from({ length: 30 }, (_, n) => message('m' + n, { body: 'Message ' + n, sentAt: 1_790_000_000 + n })));
  box().focus();
  expect(list().scrollTop).toBe(2700);
}

it('turns the pages while the cursor stays in the message box', async () => {
  await open();
  key('PageUp');
  key('PageUp');
  expect(list().scrollTop).toBe(2190);
  key('PageDown');
  expect(list().scrollTop).toBe(2445);
  expect(box()).toHaveFocus();
});

it('leaves these keys to a long draft, to an open menu, and to shortcuts', async () => {
  await open();
  key('PageUp', { ctrlKey: true });
  key('PageUp', { shiftKey: true });
  box().style.overflowY = 'auto';
  Object.defineProperty(box(), 'scrollHeight', { value: 400 });
  key('PageUp');
  press(screen.getByRole('button', { name: 'Notifications' }));
  key('PageUp');
  expect(list().scrollTop).toBe(2700);
});

it('leads Tab to a message on screen, takes the focus along from there, and goes back to writing', async () => {
  await open();
  key('PageUp');
  key('PageUp');
  key('Tab', { shiftKey: true });
  expect(article('Message 29')).toHaveAttribute('tabindex', '-1');
  expect(article('Message 24')).toHaveAttribute('tabindex', '0');
  // It stays the same one while it is in view.
  key('PageUp');
  key('PageDown');
  key('Tab', { shiftKey: true });
  expect(article('Message 24')).toHaveAttribute('tabindex', '0');

  act(() => article('Message 24').focus());
  key('PageUp');
  expect(article('Message 19')).toHaveFocus();
  key('PageDown');
  expect(article('Message 24')).toHaveFocus();
  key('ArrowUp');
  expect(article('Message 23')).toHaveFocus();
  key('Escape');
  expect(box()).toHaveFocus();
});
