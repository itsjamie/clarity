import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openGroups, pick, settled } from '@/testing/app';
import { group, message, stubServer, you } from '@/testing/groups-server';
import { press } from '@/testing/press';

const button = (name: string) => screen.getByRole('button', { name });
const editor = () => screen.getByRole('textbox', { name: 'Edit message' });

beforeEach(stubServer);

it('keeps the focus in the editor until the edit is saved, and then returns to the message', async () => {
  const { socket } = await openGroups(group());
  const typo = message('m', { author: you, body: 'Helo' });
  socket.page([typo]);
  const more = within(article('Helo')).getByRole('button', { name: 'More actions' });
  pick('Edit', more);
  expect(editor()).toHaveFocus();
  fireEvent.change(editor(), { target: { value: 'Hello' } });
  fireEvent.keyDown(editor(), { key: 'Enter' });
  expect(socket.request.command).toMatchObject({ type: 'editMessage', body: 'Hello' });
  socket.refuse('unavailable');
  await settled();
  expect(screen.getByText('Not saved. The server is busy. Try again in a moment.')).toBeVisible();
  expect(editor()).toHaveAccessibleDescription('Not saved. The server is busy. Try again in a moment.');
  expect(editor()).toHaveFocus();
  fireEvent.keyDown(editor(), { key: 'Enter' });
  socket.page([{ ...typo, body: 'Hello', revision: 1 }]);
  await settled();
  expect(screen.queryByRole('textbox', { name: 'Edit message' })).toBeNull();
  expect(screen.getByRole('article')).toHaveFocus();
});

it('explains why an edit cannot be saved and leaves Escape to an input method', async () => {
  const { socket } = await openGroups(group());
  socket.page([message('m', { author: you, body: 'Hello' })]);
  pick('Edit', within(article('Hello')).getByRole('button', { name: 'More actions' }));
  const write = (value: string) => fireEvent.change(editor(), { target: { value } });
  write(' ');
  expect(button('Save')).toBeDisabled();
  expect(editor()).toBeInvalid();
  expect(editor()).toHaveAccessibleDescription('Enter a message or cancel the edit.');
  write('x'.repeat(3073));
  expect(editor()).toHaveAccessibleDescription('Too long by 1. Shorten it to save it.');
  write('Control\u001b');
  expect(editor()).toHaveAccessibleDescription('This message has characters that can’t be sent.');
  write('Corrected');
  expect(editor()).toBeValid();
  expect(editor()).not.toHaveAccessibleDescription();
  expect(button('Save')).toBeEnabled();
  fireEvent.keyDown(editor(), { key: 'Escape', isComposing: true });
  expect(editor()).toHaveFocus();
});

it('lets someone say something about a file, and leave it without words again', async () => {
  const { socket } = await openGroups(group());
  // The server wants words with every message. Nobody sees these.
  const file = message('m', { author: you, body: 'Shared a file', attachment: { type: 'available', kind: 'text', name: 'key.txt', size: 20, expiresAt: 1_800_000_000 } });
  socket.page([file]);
  expect(screen.queryByText('Shared a file')).toBeNull();
  const more = () => within(article('key.txt')).getByRole('button', { name: 'More actions' });
  pick('Edit', more());
  expect(editor()).toHaveValue('');
  fireEvent.change(editor(), { target: { value: 'Where the key is' } });
  press(button('Save'));
  expect(socket.request.command).toMatchObject({ type: 'editMessage', body: 'Where the key is' });
  socket.page([{ ...file, body: 'Where the key is', revision: 1 }]);
  await settled();
  expect(screen.getByText('Where the key is')).toBeVisible();

  pick('Edit', more());
  fireEvent.change(editor(), { target: { value: ' ' } });
  press(button('Save'));
  expect(socket.request.command).toMatchObject({ type: 'editMessage', body: 'Shared a file' });
});

it('has no Tab stop inside of a message until the focus is there', async () => {
  const { socket } = await openGroups(group());
  socket.page([message('a', { body: 'First' }), message('b', { body: 'Second', emojiReactions: [{ emoji: '🎉', by: ['friend'] }] })]);
  const second = article('Second');
  const stops = () => [...second.querySelectorAll<HTMLElement>('a, button')].filter(({ tabIndex }) => tabIndex === 0).length;
  const box = screen.getByRole('textbox', { name: /^Message/ });
  act(() => box.focus());
  expect(second).toHaveAttribute('tabindex', '0');
  expect(stops()).toBe(0);
  act(() => second.focus());
  expect(stops()).toBeGreaterThan(5);
  // From one control to the next one nothing changes. The way out takes all of them away again.
  act(() => within(second).getByRole('button', { name: 'More actions' }).focus());
  expect(stops()).toBeGreaterThan(5);
  act(() => box.focus());
  expect(stops()).toBe(0);
});

it('leads Tab to the message someone just sent', async () => {
  const { socket } = await openGroups(group());
  socket.page([message('a', { body: 'First' }), message('b', { body: 'Second' })]);
  act(() => article('First').focus());
  expect(article('First')).toHaveAttribute('tabindex', '0');
  fireEvent.change(screen.getByRole('textbox', { name: /^Message/ }), { target: { value: 'Third' } });
  press(button('Send'));
  const { nonce } = socket.request.command as { nonce: string };
  socket.page([message('a', { body: 'First' }), message('b', { body: 'Second' }), message('c', { author: you, body: 'Third' })], { ack: nonce });
  await settled();
  expect(article('First')).toHaveAttribute('tabindex', '-1');
  expect(article('Third')).toHaveAttribute('tabindex', '0');
});
