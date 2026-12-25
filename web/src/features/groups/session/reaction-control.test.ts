import { message } from '@/testing/groups-server';
import type { ChannelState } from './channel-machine';
import type { Outcome } from './command-outcome';
import type { LocalCommand } from './groups-machine';
import { ReactionControl } from './reaction-control';

const at = { groupId: 'g', channelId: 't' };
const one = message('one', { emojiReactions: [] });
const many = [one, ...Array.from({ length: 16 }, (_, index) => message('after ' + index))];
const page = (messages = [one, message('two')]): ChannelState => ({
  kind: 'page', query: { type: 'history', ...at }, read: { kind: 'none' }, next: { kind: 'none' },
  page: { type: 'messages', ...at, messages, hasOlder: false },
});

/** A session whose answers the test gives, one after the other. */
function open(chat = page()) {
  const sent: LocalCommand[] = [];
  const answers: ((outcome: Outcome) => void)[] = [];
  const session = {
    chat, report: vi.fn(),
    getSnapshot: () => ({ chat: session.chat }),
    send: (command: LocalCommand) => {
      sent.push(command);
      return new Promise<Outcome>(answer => answers.push(answer));
    },
  };
  const control = new ReactionControl(session);
  const answer = async (outcome: Outcome = { kind: 'done' }) => {
    answers.shift()!(outcome);
    await Promise.resolve();
    await Promise.resolve();
  };
  return { control, session, sent, answer };
}

it('sends one press after the other, each about the page as it is by then', async () => {
  const { control, session, sent, answer } = open(page(many));
  control.subscribe(() => undefined);
  control.press(at, one, { emoji: '🎉', active: true });
  control.press(at, one, { emoji: '🐻', active: true });
  expect(control.getSnapshot().wishes).toEqual([{ emoji: '🎉', active: true }, { emoji: '🐻', active: true }]);
  expect(sent).toEqual([{ type: 'react', ...at, messageId: 'one', emoji: '🎉', active: true, before: 'after 15', query: undefined }]);
  // Somebody deleted what came after it.
  session.chat = page([one]);
  await answer();
  expect(control.getSnapshot()).toEqual({ wishes: [{ emoji: '🐻', active: true }] });
  expect(sent.at(-1)).toMatchObject({ emoji: '🐻', before: undefined });
  await answer();
  expect(control.getSnapshot()).toEqual({ wishes: [] });
});

it('uses the current revision on a server that compares it', async () => {
  const old = message('one', { revision: 0 });
  const { control, session, sent, answer } = open(page([old]));
  control.press(at, old, { emoji: '👍', active: true });
  control.press(at, old, { emoji: '👍', active: false });
  session.chat = page([{ ...old, revision: 1 }]);
  await answer();
  expect(sent).toMatchObject([{ type: 'setReaction', revision: 0, reaction: 'like', active: true }, { type: 'setReaction', revision: 1, active: false }]);
});

it('keeps the press behind one that was refused', async () => {
  const { control, sent, answer } = open();
  control.subscribe(() => undefined);
  control.press(at, one, { emoji: '❤️', active: true });
  control.press(at, one, { emoji: '🎉', active: true });
  await answer({ kind: 'refused', error: 'limitReached' });
  expect(sent.at(-1)).toMatchObject({ emoji: '🎉', active: true });
  expect(control.getSnapshot()).toEqual({ wishes: [{ emoji: '🎉', active: true }] });
  await answer();
  expect(control.getSnapshot()).toEqual({ wishes: [], failure: '20 different reactions are the most.' });
});

it('takes a refused press back, says why, and tries again only where that can help', async () => {
  const { control, sent, answer } = open();
  control.subscribe(() => undefined);
  control.press(at, one, { emoji: '🎉', active: true });
  await answer({ kind: 'refused', error: 'limitReached' });
  expect(control.getSnapshot()).toEqual({ wishes: [], failure: '20 different reactions are the most.' });
  control.clear();
  expect(control.getSnapshot()).toEqual({ wishes: [] });
  control.press(at, one, { emoji: '🎉', active: true });
  await answer({ kind: 'refused', error: 'rateLimited' });
  control.getSnapshot().retry!();
  expect(sent).toHaveLength(3);
  expect(control.getSnapshot()).toEqual({ wishes: [{ emoji: '🎉', active: true }] });
});

it('goes on when the message leaves the screen, and tells the app when that fails', async () => {
  const { control, session, sent, answer } = open();
  const leave = control.subscribe(() => undefined);
  control.press(at, one, { emoji: '🎉', active: true });
  control.press(at, one, { emoji: '🎉', active: false });
  leave();
  session.chat = { kind: 'closed' };
  await answer();
  expect(sent.at(-1)).toMatchObject({ emoji: '🎉', active: false, before: undefined });
  const refused: Outcome = { kind: 'refused', error: 'unavailable' };
  await answer(refused);
  expect(session.report).toHaveBeenCalledExactlyOnceWith(sent.at(-1), refused);
});
