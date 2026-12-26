import { act, fireEvent, screen, within } from '@testing-library/react';
import { article, openGroups } from '@/testing/app';
import { dan, direct, group, mara, member, message, stubServer, you } from '@/testing/groups-server';
import { press } from '@/testing/press';

const crew = group({ members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara', online: true }), member(dan, { name: 'Dan' })] });
const author = (body: string, name: string) => within(article(body)).getByRole('button', { name });
const card = (name: string) => screen.queryByRole('dialog', { name });

beforeEach(stubServer);

it('opens the card of whoever wrote a message from their name or their picture', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { body: 'Hello' }), message('d', { author: dan, body: 'Hi', sentAt: 1_790_000_100 })]);
  const name = author('Hello', 'Mara');
  name.focus();
  // The keyboard goes on inside, and comes back.
  fireEvent.click(name);
  expect(card('Mara')).toHaveTextContent('Member of Weekend crew');
  expect(within(card('Mara')!).getByRole('button', { name: 'Copy friend code' })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  expect(card('Mara')).toBeNull();
  expect(name).toHaveFocus();
  // A second press puts it away, and a press on another person shows theirs.
  const picture = article('Hello').querySelector<HTMLElement>('.message__avatar')!;
  press(picture);
  expect(card('Mara')).toBeVisible();
  press(picture);
  expect(card('Mara')).toBeNull();
  press(picture);
  press(author('Hi', 'Dan'));
  expect(card('Mara')).toBeNull();
  expect(card('Dan')).toBeVisible();
});

it('asks what an action needs to know after the card is gone', async () => {
  const { socket } = await openGroups(crew);
  socket.page([message('m', { body: 'Hello' })]);
  press(author('Hello', 'Mara'));
  press(within(card('Mara')!).getByRole('button', { name: 'Remove from group' }));
  expect(card('Mara')).toBeNull();
  press(within(screen.getByRole('dialog', { name: 'Remove Mara?' })).getByRole('button', { name: 'Remove Mara' }));
  expect(socket.request.command).toEqual({ type: 'kick', groupId: 'g', code: mara });
});

it('has no card for someone who left, or between two people', async () => {
  const { socket, router } = await openGroups(group());
  socket.page([message('m', { body: 'Hello' })]);
  expect(within(article('Hello')).queryByRole('button', { name: mara })).toBeNull();
  expect(article('Hello').querySelector('.message__avatar')).toBeNull();
  socket.push(group(), direct(mara, 'active'));
  act(() => { void router.navigate('/'); });
  press(within(screen.getByRole('navigation', { name: 'Home' })).getAllByRole('button', { name: new RegExp(mara) })[0]!);
  socket.page([message('n', { body: 'Between us' })]);
  expect(article('Between us').querySelector('.message__avatar')).toBeNull();
});
