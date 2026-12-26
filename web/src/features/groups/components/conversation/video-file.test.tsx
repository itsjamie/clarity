import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { allowPlaying } from '@/testing/playback';
import { press } from '@/testing/press';
import type { MediaInfo } from '../../session/file-machine';
import { TransferError } from '../../session/file-transfer';
import { GroupsContext } from '../../session/groups-context';
import { GroupsSession } from '../../session/groups-session';
import { Attachment } from './attachment';

const at = { groupId: 'g', channelId: 't' };
const ferry = {
  type: 'available', kind: 'video', name: 'ferry.mp4', size: 12_400_000, milliseconds: 65_000, width: 1920, height: 1080, poster: true, expiresAt: 1_790_000_000,
} satisfies MediaInfo;
const film = new Blob(['film'], { type: 'video/mp4' });

/** Videos in a history, one message for each. */
function show(...files: MediaInfo[]) {
  const session = new GroupsSession();
  const transfer = vi.spyOn(session, 'transfer').mockResolvedValue(film);
  const view = render(<GroupsContext.Provider value={session}>
    <div className="history__scroll">{files.map(file => <Attachment key={file.name} at={at} messageId={'of ' + file.name} file={file} />)}</div>
  </GroupsContext.Provider>);
  return { session, transfer, ...view };
}
const place = (name = 'ferry.mp4') => within(screen.getByRole('figure', { name }));
const video = (name?: string) => (name ? screen.getByRole('figure', { name }) : document).querySelector('video')!;
const play = async (name = 'ferry.mp4') => {
  press(place(name).getByRole('button', { name: new RegExp('^Play ' + name, 'u') }));
  await place(name).findByRole('button', { name: 'Pause' });
};
const saved = () => vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});

let open: Map<string, unknown>;
beforeEach(() => {
  open = allowPlaying();
  vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(1920);
});

it('has its place and its length before anything loads, and loads the video for a press', async () => {
  const { transfer } = show(ferry);
  expect(screen.getByRole('figure', { name: 'ferry.mp4' })).toHaveStyle({ '--width': '1920', '--height': '1080' });
  expect(place().getByText('1:05')).toBeInTheDocument();
  expect(transfer).not.toHaveBeenCalled();
  press(place().getByRole('button', { name: 'Play ferry.mp4, 1:05, 11.8 MB' }));
  // Nobody loses what they typed or where they are.
  expect(await place().findByRole('button', { name: 'Pause' })).toHaveFocus();
  expect(transfer).toHaveBeenCalledExactlyOnceWith({ ...at, action: { type: 'fetch', messageId: 'of ferry.mp4', preview: false } },
    { kind: 'download', format: 'video', name: 'ferry.mp4', size: 12_400_000 }, expect.any(AbortSignal));
  expect(video()).toHaveAttribute('src', 'blob:1');
});

it('leaves the keyboard where someone went on while it loaded', async () => {
  let arrive!: (file: Blob) => void;
  const { transfer } = show(ferry);
  transfer.mockReturnValue(new Promise(resolve => { arrive = resolve; }));
  press(place().getByRole('button', { name: /^Play/u }));
  const elsewhere = document.body.appendChild(document.createElement('textarea'));
  elsewhere.focus();
  act(() => arrive(film));
  expect(await place().findByRole('button', { name: 'Pause' })).toBeInTheDocument();
  expect(elsewhere).toHaveFocus();
  elsewhere.remove();
});

it('stops loading for another press, but not for the second one of a double click', () => {
  const { transfer } = show(ferry);
  transfer.mockReturnValue(new Promise(() => {}));
  const button = place().getByRole('button', { name: /^Play/u });
  fireEvent.click(button, { detail: 1 });
  fireEvent.click(button, { detail: 2 });
  expect(button).toHaveAccessibleName('Cancel loading ferry.mp4');
  expect(place().getByRole('status')).toHaveTextContent('Loading…');
  const signal = transfer.mock.calls[0]![2];
  expect(signal.aborted).toBe(false);
  press(button);
  expect(signal.aborted).toBe(true);
  expect(button).toHaveAccessibleName(/^Play/u);
});

it('says why it did not come, and tries again', async () => {
  const { transfer } = show(ferry);
  transfer.mockRejectedValueOnce(new TransferError('notFound'));
  press(place().getByRole('button', { name: /^Play/u }));
  expect(await place().findByRole('alert')).toHaveTextContent('This file is no longer available.');
  press(place().getByRole('button', { name: 'Try again' }));
  expect(await place().findByRole('button', { name: 'Pause' })).toBeInTheDocument();
  expect(place().queryByRole('alert')).toBeNull();
});

it('keeps one file at a time, and goes on where it was', async () => {
  const { transfer, unmount } = show(ferry, { ...ferry, name: 'cabin.webm' });
  await play();
  video().currentTime = 12;
  fireEvent.timeUpdate(video());
  await play('cabin.webm');
  expect([...open.keys()]).toEqual(['blob:2']);
  expect(place().getByRole('button', { name: /^Play/u })).toBeInTheDocument();
  await play();
  expect(transfer).toHaveBeenCalledTimes(3);
  expect(video('ferry.mp4').currentTime).toBe(12);
  unmount();
  expect(open.size).toBe(0);
});

it.each([
  ['the browser gives up on it', () => fireEvent.error(video())],
  ['only its sound would play', () => {
    vi.spyOn(HTMLVideoElement.prototype, 'videoWidth', 'get').mockReturnValue(0);
    fireEvent.loadedMetadata(video());
  }],
])('can still be saved when %s', async (_, meet) => {
  const { transfer } = show({ ...ferry, name: 'IMG_0042.mov', poster: false });
  await play('IMG_0042.mov');
  meet();
  const words = place('IMG_0042.mov');
  expect(words.getByText('Your browser can’t play this video.')).toBeInTheDocument();
  expect(words.getByText('IMG_0042.mov')).toBeInTheDocument();
  expect(words.getByText('1:05')).toBeInTheDocument();
  const click = saved();
  press(words.getByRole('button', { name: 'Download IMG_0042.mov' }));
  expect(click).toHaveBeenCalled();
  expect(transfer).toHaveBeenCalledTimes(1);
});

it('has its name where the server has no still', () => {
  show({ ...ferry, poster: false }, { ...ferry, name: 'cabin.webm' });
  expect(place().getByText('ferry.mp4')).toBeInTheDocument();
  expect(place('cabin.webm').queryByText('cabin.webm')).toBeNull();
});

describe('The player', () => {
  const look = (at: number, more = {}) => {
    Object.assign(video(), { currentTime: at, ...more });
    fireEvent.timeUpdate(video());
  };
  const position = () => place().getByRole('slider', { name: 'Position' });

  it('shows where it is, and goes where someone wants', async () => {
    show(ferry);
    await play();
    look(12.4);
    expect(position()).toHaveAttribute('aria-valuetext', '0:12 of 1:05');
    fireEvent.change(position(), { target: { value: '40' } });
    expect(video().currentTime).toBe(40);
    fireEvent.keyDown(position(), { key: 'ArrowRight' });
    expect(video().currentTime).toBe(45);
    // On a button the arrows do the same, and no further than there is something.
    fireEvent.keyDown(place().getByRole('button', { name: 'Pause' }), { key: 'ArrowLeft' });
    expect(video().currentTime).toBe(40);
    look(63);
    fireEvent.keyDown(place().getByRole('button', { name: 'Pause' }), { key: 'ArrowRight' });
    expect(video().currentTime).toBe(65);
  });

  it('pauses with a press on the picture or with the space bar, and goes on the same way', async () => {
    show(ferry);
    await play();
    press(video());
    expect(video().paused).toBe(true);
    expect(await place().findByRole('button', { name: 'Play' })).toBeInTheDocument();
    fireEvent.keyDown(video().parentElement!, { key: ' ' });
    expect(video().paused).toBe(false);
    // The slider does not need it either, and a dialog around it would.
    expect(fireEvent.keyDown(position(), { key: 'Enter' })).toBe(false);
    expect(video().paused).toBe(true);
  });

  it('plays through the speakers someone chose, or without sound', async () => {
    const setSinkId = vi.fn().mockResolvedValue(undefined);
    Object.assign(HTMLMediaElement.prototype, { setSinkId });
    onTestFinished(() => { Reflect.deleteProperty(HTMLMediaElement.prototype, 'setSinkId'); });
    const { session } = show(ferry, { ...ferry, name: 'cabin.webm' });
    session.media.preferences.output = 'headset';
    await play();
    expect(setSinkId).toHaveBeenCalledExactlyOnceWith('headset');
    expect(video().muted).toBe(false);
    setSinkId.mockRejectedValue(new DOMException('Gone', 'NotFoundError'));
    await play('cabin.webm');
    expect(video('cabin.webm').muted).toBe(true);
  });

  it('stops what else plays, and stops for it', async () => {
    const { session } = show(ferry);
    const voice = vi.fn();
    session.playing.begin(voice);
    await play();
    expect(voice).toHaveBeenCalledOnce();
    act(() => { session.playing.begin(voice); });
    expect(video().paused).toBe(true);
  });

  it('is as loud as the one before', async () => {
    show(ferry, { ...ferry, name: 'cabin.webm' });
    await play();
    press(place().getByRole('button', { name: 'Volume' }));
    const loud = screen.getByRole('slider', { name: 'Volume' });
    fireEvent.change(loud, { target: { value: '30' } });
    expect(video().volume).toBe(0.3);
    await play('cabin.webm');
    expect(video('cabin.webm').volume).toBe(0.3);
    fireEvent.change(loud, { target: { value: '100' } });
  });

  it('saves what is here already', async () => {
    const { transfer } = show(ferry);
    await play();
    const click = saved();
    press(place().getByRole('button', { name: 'Download ferry.mp4' }));
    expect(click).toHaveBeenCalled();
    expect(transfer).toHaveBeenCalledTimes(1);
  });
});
