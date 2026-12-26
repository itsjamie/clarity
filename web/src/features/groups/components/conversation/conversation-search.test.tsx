import { fireEvent, screen, waitFor } from '@testing-library/react';
import { openGroups } from '@/testing/app';
import { group, message, stubServer } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';

const opener = () => screen.getByRole('button', { name: 'Search messages' });
const field = () => screen.getByRole('searchbox', { name: 'Search messages' });
const composer = () => screen.getByRole('textbox', { name: 'Message #general' });
const shortcut = () => fireEvent.keyDown(document.activeElement!, { key: 'f', ctrlKey: true });
const escape = () => fireEvent.keyDown(field(), { key: 'Escape' });

beforeEach(stubServer);

it('goes back to where someone was before the search', async () => {
  const { socket } = await openGroups(group());
  socket.page([message('m', { body: 'hello' })]);
  // From a message.
  const from = screen.getByRole('article');
  from.focus();
  shortcut();
  await waitFor(() => expect(field()).toHaveFocus());
  escape();
  await waitFor(() => expect(from).toHaveFocus());
  // With the mouse, and nobody wants to write to a button.
  press(opener());
  expect(field()).toHaveFocus();
  escape();
  await waitFor(() => expect(composer()).toHaveFocus());
  // With the keyboard, on the button.
  opener().focus();
  fireEvent.click(opener());
  expect(field()).toHaveFocus();
  press(screen.getByRole('button', { name: 'Close search' }));
  await waitFor(() => expect(opener()).toHaveFocus());
});

it('opens no keyboard on a touch screen when the search closes', async () => {
  setMedia(TOUCH);
  const { socket } = await openGroups(group());
  socket.page([message('m', { body: 'hello' })]);
  press(opener());
  press(screen.getByRole('button', { name: 'Close search' }));
  await waitFor(() => expect(opener()).toHaveFocus());
});
