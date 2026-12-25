import { act, fireEvent, render, screen } from '@testing-library/react';
import type { Media } from '@/generated/protocol';
import { press } from '@/testing/press';
import { stubSpeakers } from '@/testing/recorder';
import { TransferError } from '../../session/file-transfer';
import { GroupsContext } from '../../session/groups-context';
import { GroupsSession } from '../../session/groups-session';
import { Attachment } from './attachment';

const at = { groupId: 'g', channelId: 't' };
const spoken: Media = { type: 'available', kind: 'voice', name: 'Voice message.webm', size: 5, milliseconds: 72_000, waveform: [0, 31, 4], poster: false, expiresAt: 1 };
const button = (name: string) => screen.getByRole('button', { name });
const place = () => screen.getByRole('slider', { name: 'Position' });

/** Shows a voice message in a history. */
function open() {
  const speakers = stubSpeakers();
  const session = new GroupsSession();
  const transfer = vi.spyOn(session, 'transfer').mockResolvedValue(new Blob(['sound']));
  render(<GroupsContext.Provider value={session}><Attachment at={at} messageId="m" file={spoken} /></GroupsContext.Provider>);
  return { speakers, transfer };
}

it('moves its file at the first press, and shows where it is', async () => {
  const { speakers, transfer } = open();
  expect(screen.getByRole('group', { name: 'Voice message (1:12)' })).toHaveTextContent('1:12');
  expect(transfer).not.toHaveBeenCalled();
  press(button('Play'));
  expect(transfer).toHaveBeenCalledExactlyOnceWith({ ...at, action: { type: 'fetch', messageId: 'm', preview: false } },
    { kind: 'download', format: 'voice', name: 'Voice message.webm', size: 5 }, expect.any(AbortSignal));
  await act(() => vi.waitFor(() => expect(speakers.heard).toBeDefined()));
  expect(button('Pause')).toBeVisible();
  // The arrow keys go further than one bar.
  fireEvent.keyDown(place(), { key: 'ArrowRight' });
  expect(speakers.sound.currentTime).toBe(5);
  expect(place()).toHaveAttribute('aria-valuetext', '0:05 of 1:12');
  expect(screen.getByRole('group')).toHaveTextContent('0:05 / 1:12');
  press(button('Speed 1×'));
  expect(button('Speed 1.5×')).toHaveTextContent('1.5×');
  expect(speakers.sound.playbackRate).toBe(1.5);
  // Saving it needs no other transfer.
  const saved = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  press(button('Download voice message'));
  expect(saved).toHaveBeenCalledOnce();
  expect(transfer).toHaveBeenCalledOnce();
});

it('says why it did not come, and tries again', async () => {
  const { speakers, transfer } = open();
  transfer.mockRejectedValueOnce(new TransferError('limitReached'));
  press(button('Play'));
  expect(await screen.findByRole('alert')).toHaveTextContent('The server is busy. Try again in a moment.');
  press(button('Play'));
  await act(() => vi.waitFor(() => expect(speakers.heard).toBeDefined()));
  expect(screen.queryByRole('alert')).toBeNull();
});

it('can still be saved where the browser cannot play it', async () => {
  const { speakers } = open();
  press(button('Play'));
  await act(() => vi.waitFor(() => expect(speakers.heard).toBeDefined()));
  act(() => speakers.sound.tell('error'));
  expect(screen.getByRole('alert')).toHaveTextContent('Your browser can’t play this voice message. Download it to listen to it.');
  expect(button('Play')).toHaveAttribute('aria-disabled', 'true');
  expect(place()).toBeDisabled();
  expect(button('Download voice message')).not.toHaveAttribute('aria-disabled');
});
