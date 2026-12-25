import { fireEvent, screen, waitFor, within } from '@testing-library/react';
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

it('searches with a button, distinguishes partial results and keeps the draft', async () => {
  const { socket } = await openGroups(group());
  const recent = message('m', { body: 'Bring the tent' });
  socket.page([recent]);
  fireEvent.change(composer(), { target: { value: 'Unsent' } });
  press(opener());
  const submit = within(screen.getByRole('search')).getByRole('button', { name: 'Search' });
  fireEvent.change(field(), { target: { value: '   ' } });
  expect(submit).toBeDisabled();
  fireEvent.change(field(), { target: { value: ' tent ' } });
  press(submit);
  expect(socket.request.command).toMatchObject({ type: 'searchMessages', query: 'tent' });
  expect(submit).toHaveAttribute('aria-busy', 'true');
  socket.page([recent], { hasOlder: true });
  expect(submit).not.toHaveAttribute('aria-busy');
  expect(screen.getByText('At least 1 match').closest('[aria-live]')).toHaveAttribute('aria-live', 'polite');
  press(screen.getByRole('button', { name: 'Earlier results' }));
  socket.page([message('l', { body: 'Who has a tent?' })]);
  expect(screen.getByText('2 matches')).toBeVisible();
  fireEvent.change(field(), { target: { value: 'kettle' } });
  press(submit);
  socket.page([]);
  expect(screen.getByText('0 matches')).toBeVisible();
  press(screen.getByRole('button', { name: 'Close search' }));
  expect(screen.queryByText('0 matches')).toBeNull();
  expect(composer()).toHaveValue('Unsent');
});

it('leaves the search shortcut and Escape to the active input method', async () => {
  const { socket } = await openGroups(group());
  socket.page([]);
  fireEvent.keyDown(composer(), { key: 'f', ctrlKey: true, isComposing: true });
  expect(opener()).toBeVisible();
  press(opener());
  fireEvent.keyDown(field(), { key: 'Escape', keyCode: 229 });
  expect(field()).toHaveFocus();
});

it('closes search with Escape from either button and restores the draft focus', async () => {
  const { socket } = await openGroups(group());
  socket.page([]);
  for (const name of ['Search', 'Close search']) {
    composer().focus();
    shortcut();
    await waitFor(() => expect(field()).toHaveFocus());
    fireEvent.change(field(), { target: { value: 'tent' } });
    const button = within(screen.getByRole('search')).getByRole('button', { name });
    button.focus();
    fireEvent.keyDown(button, { key: 'Escape' });
    await waitFor(() => expect(composer()).toHaveFocus());
    expect(screen.queryByRole('search')).toBeNull();
  }
});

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
