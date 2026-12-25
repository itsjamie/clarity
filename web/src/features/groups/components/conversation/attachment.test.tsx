import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import type { Attachment as AnyFile, Media } from '@/generated/protocol';
import { press } from '@/testing/press';
import { TransferError } from '../../session/file-transfer';
import { GroupsContext } from '../../session/groups-context';
import { GroupsSession } from '../../session/groups-session';
import { Pictures } from '../../session/pictures';
import { Attachment } from './attachment';

const at = { groupId: 'g', channelId: 't' };
const photo = { type: 'available', kind: 'png', name: 'cabin.png', size: 2_400_000, expiresAt: 1_790_000_000 } satisfies AnyFile;
/** The start of a PNG of 1200 by 800. */
const original = new Blob([new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 4, 176, 0, 0, 3, 32])]);

/** Shows a file in a history. The test decides what the server answers. */
function open(file: AnyFile | Media, fetchSmall: () => Promise<Blob>) {
  const session = new GroupsSession();
  const pictures = new Pictures({ fetch: vi.fn(fetchSmall), free: () => true });
  Object.assign(session, { pictures });
  const transfer = vi.spyOn(session, 'transfer').mockResolvedValue(original);
  render(<GroupsContext.Provider value={session}>
    <div className="history__scroll"><Attachment at={at} messageId="m" file={file} /></div>
  </GroupsContext.Provider>);
  return { transfer, scrollTo: () => act(() => reach()) };
}

let reach: () => void;
beforeEach(() => {
  vi.stubGlobal('IntersectionObserver', class {
    constructor(private readonly tell: (entries: { isIntersecting: boolean }[]) => void) {}
    observe() { reach = () => this.tell([{ isIntersecting: true }]); }
    disconnect() {}
  });
  vi.stubGlobal('createImageBitmap', () => Promise.resolve({ width: 384, height: 256, close: vi.fn() }));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
});
afterEach(() => vi.unstubAllGlobals());

it('shows a picture by itself once it comes near the screen, without the original', async () => {
  const { transfer, scrollTo } = open(photo, () => Promise.resolve(new Blob()));
  expect(screen.queryByRole('img', { name: 'cabin.png' })).toBeNull();
  scrollTo();
  expect(await screen.findByRole('img', { name: 'cabin.png' })).toHaveAttribute('width', '384');
  expect(transfer).not.toHaveBeenCalled();
});

it('opens the original large and goes back to the message on Escape', async () => {
  const { transfer, scrollTo } = open(photo, () => Promise.resolve(new Blob()));
  scrollTo();
  await screen.findByRole('img', { name: 'cabin.png' });
  const picture = screen.getByRole('button', { name: 'Open cabin.png' });
  press(picture);
  const viewer = screen.getByRole('dialog', { name: 'cabin.png' });
  expect(viewer).toHaveTextContent('2.3 MB, until');
  expect(within(viewer).getByRole('img', { name: 'cabin.png' })).toBeInTheDocument();
  expect(transfer).toHaveBeenCalledExactlyOnceWith({ ...at, action: { type: 'fetch', messageId: 'm', preview: false } },
    { kind: 'download', format: 'png', name: 'cabin.png', size: 2_400_000 }, expect.any(AbortSignal));
  await waitFor(() => expect(within(viewer).queryByText('Loading…')).toBeNull());
  // Saving it needs no other transfer.
  vi.stubGlobal('URL', { createObjectURL: () => 'blob:saved', revokeObjectURL: () => {} });
  const saved = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  press(within(viewer).getByRole('button', { name: 'Download cabin.png' }));
  expect(saved).toHaveBeenCalled();
  expect(transfer).toHaveBeenCalledTimes(1);
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(picture).toHaveFocus();
});

it('offers another try when the original does not come', async () => {
  const { transfer } = open(photo, () => Promise.resolve(new Blob()));
  transfer.mockRejectedValueOnce(new TransferError('limitReached'));
  press(screen.getByRole('button', { name: 'Open cabin.png' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('The server is busy. Try again in a moment.');
  press(screen.getByRole('button', { name: 'Try again' }));
  // The button is gone, and the keyboard stays where it was.
  expect(document.activeElement).toHaveTextContent(/^Loading…$/);
  expect(await within(screen.getByRole('dialog')).findByRole('img', { name: 'cabin.png' })).toBeInTheDocument();
  expect(screen.queryByRole('alert')).toBeNull();
});

it('does not draw a file that is not what it says', async () => {
  const { transfer } = open(photo, () => Promise.resolve(new Blob()));
  transfer.mockResolvedValue(new Blob(['<svg/>']));
  press(screen.getByRole('button', { name: 'Open cabin.png' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('This picture can’t be shown here. You can still download it.');
  expect(within(screen.getByRole('dialog')).queryByRole('img')).toBeNull();
});

it('stays a file when the picture does not come, and says why once someone asks', async () => {
  const { scrollTo } = open(photo, () => Promise.reject(new TransferError('notFound')));
  scrollTo();
  const show = await screen.findByRole('button', { name: 'Show image' });
  expect(screen.getByText('cabin.png')).toBeInTheDocument();
  expect(screen.queryByRole('alert')).toBeNull();
  press(show);
  expect(await screen.findByRole('alert')).toHaveTextContent('This file is no longer available.');
  expect(screen.getByRole('button', { name: 'Download cabin.png' })).toBeInTheDocument();
});

it('shows a text file with its size and the minute it goes, and nothing of what is in it', () => {
  const end = new Date(2026, 11, 31, 14, 30);
  open({ ...photo, kind: 'text', name: 'packing list.txt', size: 900, expiresAt: end.getTime() / 1000 }, () => Promise.reject(new Error('never')));
  expect(screen.getByText('packing list.txt')).toBeInTheDocument();
  const [day, time] = [end.toLocaleDateString(undefined, { month: 'long', day: 'numeric' }), end.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })];
  expect(screen.getByText(new RegExp('^1 KB, until ' + day + '.* ' + time + '$', 'u'))).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Show image' })).toBeNull();
});
