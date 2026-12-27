import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { saveAppSettings } from '@/lib/settings/app-settings';
import { settled } from '@/testing/app';
import { call, crew, crewMembers, devices, grant, inCall, join, panel, person, pictureTrack, screenOf, shared, sidebar, sourceOf, stubPlayback, tell } from '@/testing/call';
import { dan, mara, member, stubServer, you } from '@/testing/groups-server';
import { setMedia, TOUCH } from '@/testing/media';
import { press } from '@/testing/press';
import { audio } from '@/testing/voice';

vi.mock('@/features/voice/voice-engine', () => import('@/testing/voice'));

const eve = 'clr-GGGG-HHHH';
const alex = 'clr-JJJJ-KKKK';
const sam = 'clr-MMMM-NNNN';
const others = [...crewMembers, member(dan, { name: 'Dan' }), member(eve, { name: 'Eve' })];
const people = [person(you), person(mara, { muted: false }), person(dan), person(eve)];

const button = (name: string) => call().getByRole('button', { name });
const card = (name: string) => within(screen.getByRole('dialog', { name }));
const tile = (name: string) => within(call().getByRole('list', { name: 'People in the call' })).getByRole('button', { name }).closest('li')!;
const picture = (name: string) => within(call().getByRole('figure', { name: 'Screen of ' + name }));
const notice = (text: string) => within(call().getByText(text).closest<HTMLElement>('.ui-banner')!);
const watching = (name: string, more = {}) => screenOf(name, { watching: true, track: pictureTrack(name), ...more });
const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });
const arrives = (name: string) => {
  const video = picture(name).getByLabelText('Screen from ' + name);
  Object.defineProperties(video, { videoWidth: { value: 1920 }, videoHeight: { value: 1080 } });
  fireEvent(video, new Event('loadeddata'));
};

async function together(change: Parameters<typeof tell>[0] = {}, extra: typeof others = []) {
  const app = await inCall();
  app.socket.push({ ...crew, members: [...others, ...extra] });
  tell({ participants: people, ...change });
  return app;
}

/** The room of a window that is 1280 by 800, or another one. */
function giveRoom(width = 976, height = 683) {
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(width);
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(height);
}

beforeEach(() => {
  localStorage.clear();
  vi.clearAllMocks();
  stubServer();
  stubPlayback();
  devices({ getDisplayMedia: vi.fn() });
});
afterEach(() => {
  Reflect.deleteProperty(navigator, 'mediaDevices');
  Reflect.deleteProperty(document, 'pictureInPictureEnabled');
  Reflect.deleteProperty(document, 'fullscreenElement');
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('someone in the call', () => {
  it('has a card with what you hear of them, on the stage and in the sidebar, and the tile shows a changed volume', async () => {
    await together();
    press(within(tile('Mara')).getByRole('button', { name: 'Mara' }));
    fireEvent.change(card('Mara').getByRole('slider', { name: 'Voice volume' }), { target: { value: '40' } });
    expect(audio.volume).toHaveBeenCalledWith('id-' + mara, 40);
    expect(tile('Mara')).not.toHaveTextContent('Volume');
    tell({ participants: people.map(item => item.name === mara ? { ...item, volume: 40 } : item) });
    expect(tile('Mara')).toHaveTextContent('Volume 40%');
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(within(tile('Mara')).getByRole('button', { name: 'Mara' })).toHaveFocus();
    press(sidebar().getByRole('button', { name: 'Mara' }));
    expect(card('Mara').getByRole('slider', { name: 'Voice volume' })).toHaveValue('40');
    press(card('Mara').getByRole('switch', { name: 'Mute for me' }));
    expect(audio.localMute).toHaveBeenCalledWith('id-' + mara, true);
    tell({ participants: people.map(item => item.name === mara ? { ...item, volume: 40, locallyMuted: true } : item) });
    expect(card('Mara').getByRole('slider', { name: 'Voice volume' })).toBeDisabled();
    expect(tile('Mara')).toHaveTextContent('Muted for you');
    expect(tile('Mara')).not.toHaveTextContent('Volume 40%');
  });

  it('has the same card before you join, without the sound', async () => {
    const { socket } = await inCall();
    press(panel().getByRole('button', { name: 'Leave call' }));
    socket.roster({ ...crew, members: others.map(item => item.code === dan ? { ...item, online: true, voiceChannelId: 'd' } : item) });
    press(sidebar().getByRole('button', { name: 'Dan' }));
    expect(card('Dan').getByRole('button', { name: 'Message' })).toBeVisible();
    expect(card('Dan').getByText('You can write once both of you agree.')).toBeVisible();
    expect(card('Dan').queryByRole('slider')).toBeNull();
  });

  it('keeps their state beside their name, and lights up while they talk', async () => {
    await together({ pushToTalk: true });
    giveRoom();
    expect(tile('Dan')).toHaveTextContent('Muted');
    expect(tile('Mara')).not.toHaveTextContent('Muted');
    expect(tile('Mara')).not.toHaveAttribute('data-speaking');
    tell({ participants: people.map(item => item.name === mara ? { ...item, speaking: true } : item) });
    expect(tile('Mara')).toHaveAttribute('data-speaking');
    tell({ deafened: true });
    expect(tile('Me')).toHaveTextContent('Deafened');
    // State only: a tile has no buttons besides the person.
    expect(within(tile('Dan')).getAllByRole('button')).toHaveLength(1);
  });

  it('has the same place on the stage and in the sidebar, whichever way the call meets people', async () => {
    await together({ participants: [person(eve), person(dan), person(you), person(mara)] });
    const names = ['Me', 'Mara', 'Dan', 'Eve'];
    expect(within(call().getByRole('list', { name: 'People in the call' })).getAllByRole('button').map(item => item.textContent)).toEqual(names);
    const rows = names.map(name => sidebar().getByText(name));
    rows.slice(1).forEach((row, index) => expect(rows[index]!.compareDocumentPosition(row)).toBe(Node.DOCUMENT_POSITION_FOLLOWING));
  });

  it('is within reach of a mouse wheel where there is room for one line only', async () => {
    giveRoom(457, 540);
    await together({ screens: [watching(mara), watching(dan)] });
    const line = call().getByRole('list', { name: 'People in the call' });
    expect(line).toHaveAttribute('data-line');
    fireEvent.wheel(line, { deltaY: 100 });
    expect(line.scrollLeft).toBe(100);
    // A trackpad does it by itself.
    fireEvent.wheel(line, { deltaX: 30, deltaY: 4 });
    expect(line.scrollLeft).toBe(100);
  });

  it('is a small face in the bar while the pictures need all of the stage, and says the same', async () => {
    giveRoom(1280, 720);
    await together({ screens: [watching(mara, { paused: true }), screenOf(dan)] });
    const faces = within(call().getByRole('list', { name: 'People in the call' })).getAllByRole('button').map(item => item.getAttribute('aria-label'));
    expect(faces).toEqual(['Mara, Screen paused', 'Dan, Muted, Sharing a screen', 'Watch Dan', 'Me (you), Muted', 'Eve, Muted']);
  });
});

describe('a screen that someone shares', () => {
  it('is watched by choice, and has the keyboard as soon as it is there', async () => {
    await together({ screens: [screenOf(mara)] });
    expect(call().queryByRole('figure')).toBeNull();
    const watch = button('Watch Mara');
    act(() => watch.focus());
    press(watch);
    expect(audio.watch).toHaveBeenCalledExactlyOnceWith('screen-' + mara, true, undefined);
    tell({ screens: [watching(mara)] });
    expect(call().getByRole('figure', { name: 'Screen of Mara' })).toHaveFocus();
    expect(picture('Mara').getByRole('status')).toHaveTextContent('Waiting for the picture…');
    expect(call().queryByRole('button', { name: 'Watch Mara' })).toBeNull();
    press(picture('Mara').getByRole('button', { name: 'Stop watching' }));
    expect(audio.watch).toHaveBeenLastCalledWith('screen-' + mara, false);
    tell({ screens: [screenOf(mara)] });
    expect(button('Watch Mara')).toHaveFocus();
  });

  it('can be watched from the card of the person, which shows the call', async () => {
    await together({ screens: [screenOf(mara)] });
    press(sidebar().getByRole('button', { name: 'general' }));
    press(sidebar().getByRole('button', { name: 'Mara' }));
    press(card('Mara').getByRole('button', { name: 'Watch screen' }));
    expect(audio.watch).toHaveBeenCalledWith('screen-' + mara, true, undefined);
    await settled();
    tell({ screens: [watching(mara)] });
    expect(call().getByRole('figure', { name: 'Screen of Mara' })).toHaveFocus();
  });

  it.each([
    ['on the stage', () => press(button('Watch Eve'))],
    ['on the card of the person', () => {
      press(sidebar().getByRole('button', { name: 'Eve' }));
      press(card('Eve').getByRole('button', { name: 'Watch screen' }));
    }],
  ])('takes the place of another one when you watch four, which it asks %s', async (_, ask) => {
    await together({
      participants: [...people, person(alex), person(sam)],
      screens: [watching(mara), watching(dan), watching(alex), watching(sam), screenOf(eve)],
    }, [member(alex, { name: 'Alex' }), member(sam, { name: 'Sam' })]);
    expect(call().getAllByRole('figure')).toHaveLength(4);
    ask();
    const menu = within(screen.getByRole('menu'));
    expect(menu.getByText("You're watching four screens. Choose one to replace.")).toBeVisible();
    expect(menu.getAllByRole('menuitem').map(item => item.textContent)).toEqual(['Mara', 'Dan', 'Alex', 'Sam']);
    press(menu.getByRole('menuitem', { name: 'Dan' }));
    expect(audio.watch).toHaveBeenCalledExactlyOnceWith('screen-' + eve, true, 'screen-' + dan);
    expect(screen.queryByRole('dialog', { name: 'Eve' })).toBeNull();
  });

  it('has a volume only when it has sound, and a smaller picture for a slow connection', async () => {
    await together({ screens: [watching(mara, { hasAudio: true, volume: 80, stats: { width: 1920, height: 1080, fps: 30, kbps: 4100, loss: 0 } }), watching(dan)] });
    expect(picture('Dan').queryByRole('button', { name: 'Volume' })).toBeNull();
    press(picture('Mara').getByRole('button', { name: 'Volume' }));
    fireEvent.change(screen.getByRole('slider', { name: 'Screen volume' }), { target: { value: '0' } });
    expect(audio.screenVolume).toHaveBeenCalledWith('screen-' + mara, 0);
    press(picture('Mara').getByRole('button', { name: 'Picture quality' }));
    const quality = card('Picture quality');
    expect(quality.getByText('1920 × 1080')).toBeVisible();
    press(quality.getByRole('switch', { name: 'Save bandwidth' }));
    expect(audio.screenQuality).toHaveBeenCalledWith('screen-' + mara, 'saving');
  });

  it('says that it is paused, and that it may arrive smaller', async () => {
    await together({ screens: [watching(mara, { paused: true }), watching(dan, { quality: { kind: 'limited', reason: 'speech' } })] });
    expect(picture('Mara').getByRole('status')).toHaveTextContent('Screen paused');
    expect(picture('Mara').queryByText('LIVE')).toBeNull();
    expect(picture('Mara').queryByLabelText('Screen from Mara')).toBeNull();
    expect(picture('Dan').getByText('Smaller, so voices stay clear')).toBeVisible();
    expect(tile('Mara')).toHaveTextContent('Paused');
    expect(sidebar().getByRole('button', { name: 'Mara' }).closest('.ui-nav-row')).toHaveTextContent('Paused');
  });

  it('has its tools over the picture only while someone needs them there', async () => {
    await together();
    vi.useFakeTimers();
    const screens = [watching(mara), watching(dan)] as const;
    tell({ screens: [...screens] });
    const [one, other] = ['Mara', 'Dan'].map(name => call().getByRole('figure', { name: 'Screen of ' + name }));
    const tools = () => [one, other].map(figure => !figure!.hasAttribute('data-quiet'));
    const move = (figure: Element) => fireEvent.pointerMove(figure, { pointerType: 'mouse' });
    // As long as there is no picture they are in nobody's way.
    wait(10_000);
    expect(tools()).toEqual([true, true]);
    expect(picture('Mara').queryByText('LIVE')).toBeNull();
    arrives('Mara');
    arrives('Dan');
    expect(picture('Mara').getByText('LIVE')).toBeVisible();
    expect(tools()).toEqual([true, true]);
    wait(3_000);
    expect(tools()).toEqual([false, false]);
    move(one!);
    expect(tools()).toEqual([true, false]);
    fireEvent.pointerLeave(one!, { pointerType: 'mouse' });
    expect(tools()).toEqual([false, false]);
    fireEvent.keyDown(other!, { key: 'Tab' });
    expect(tools()).toEqual([false, true]);
    // A finger shows them and puts them away.
    const tap = () => {
      fireEvent.pointerDown(one!, { pointerType: 'touch' });
      fireEvent.click(one!);
    };
    tap();
    expect(tools()).toEqual([true, true]);
    tap();
    expect(tools()).toEqual([false, true]);
    tell({ screens: [{ ...screens[0], paused: true }, screens[1]] });
    wait(10_000);
    expect(tools()).toEqual([true, false]);
  });

  it('leaves the screen inline and explains when the browser blocks a window', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null);
    giveRoom();
    await together({ screens: [watching(mara)] });
    press(picture('Mara').getByRole('button', { name: 'Open in a window' }));
    expect(picture('Mara').getByRole('alert')).toHaveTextContent('Allow pop-ups');
    expect(picture('Mara').getByLabelText('Screen from Mara')).toBeVisible();
  });

  it('keeps four separate windows, brings back just one and closes the rest on leave', async () => {
    const frames: HTMLIFrameElement[] = [];
    const opened = vi.spyOn(window, 'open').mockImplementation(() => {
      const frame = document.createElement('iframe');
      frames.push(frame);
      document.body.appendChild(frame);
      const child = frame.contentWindow!;
      vi.spyOn(child.document.createElement('video').constructor.prototype as HTMLVideoElement, 'play').mockResolvedValue();
      vi.spyOn(child, 'close').mockImplementation(() => {
        Object.defineProperty(child, 'closed', { value: true });
        child.dispatchEvent(new Event('pagehide'));
      });
      return child;
    });
    try {
      giveRoom();
      const screens = [watching(mara), watching(dan, { hasAudio: true }), watching(eve), watching(alex)];
      await together({ participants: [...people, person(alex)], screens }, [member(alex, { name: 'Alex' })]);
      for (const name of ['Mara', 'Dan', 'Eve', 'Alex']) {
        press(picture(name).getByRole('button', { name: 'Open in a window' }));
        const body = frames.at(-1)!.contentDocument!.body;
        const video = within(body).getByLabelText<HTMLVideoElement>('Screen from ' + name);
        expect(video.srcObject).toMatchObject({ tracks: [screens[frames.length - 1]!.track] });
        expect(video.muted).toBe(true);
      }
      expect(new Set(opened.mock.calls.map(args => args[2])).size).toBe(4);
      expect(call().queryByRole('figure')).toBeNull();
      const danWindow = within(frames[1]!.contentDocument!.body);
      fireEvent.change(danWindow.getByRole('slider'), { target: { value: '42' } });
      expect(audio.screenVolume).toHaveBeenCalledWith('screen-' + dan, 42);
      tell({ screens: screens.map((s, i) => i === 1 ? { ...s, paused: true } : s) });
      expect(danWindow.getByRole('status')).toHaveTextContent('Screen paused');
      press(danWindow.getByRole('button', { name: 'Bring back to the call' }));
      expect(picture('Dan').getByRole('status')).toHaveTextContent('Screen paused');
      expect(call().getAllByRole('figure')).toHaveLength(1);
      expect(frames.map(frame => !!frame.contentWindow!.closed)).toEqual([false, true, false, false]);
      expect(audio.watch).not.toHaveBeenCalled();
      tell({ screens: [] });
      expect(frames.every(frame => frame.contentWindow!.closed)).toBe(true);
    } finally {
      for (const frame of frames) frame.remove();
    }
  });

  it('plays in native picture in picture, and comes back from there', async () => {
    Object.defineProperty(document, 'pictureInPictureEnabled', { configurable: true, value: true });
    const request = vi.fn(() => Promise.resolve());
    const exit = vi.fn(() => Promise.resolve());
    Object.assign(HTMLVideoElement.prototype, { requestPictureInPicture: request });
    Object.assign(document, { exitPictureInPicture: exit });
    giveRoom();
    await together({ screens: [watching(mara)] });
    press(picture('Mara').getByRole('button', { name: 'Picture in picture' }));
    expect(request).toHaveBeenCalledOnce();
    const video = picture('Mara').getByLabelText('Screen from Mara');
    fireEvent(video, new Event('enterpictureinpicture'));
    expect(call().queryByRole('figure')).toBeNull();
    expect(tile('Mara')).toHaveTextContent('In its own window');
    expect(button('Bring back')).toHaveFocus();
    expect(button('Stop watching Mara')).toBeVisible();
    // It goes on there while you look at something else.
    press(sidebar().getByRole('button', { name: 'general' }));
    expect(video).toBeInTheDocument();
    press(panel().getByRole('button', { name: 'Open the call in Lounge' }));
    await settled();
    press(button('Bring back'));
    expect(exit).toHaveBeenCalledOnce();
    fireEvent(video, new Event('leavepictureinpicture'));
    expect(call().getByRole('figure', { name: 'Screen of Mara' })).toHaveFocus();
  });

  it('keeps its own window without a picture, and says there why', async () => {
    const words = vi.fn();
    const stop = vi.fn();
    const standIn = { getTracks: () => [{ stop }] };
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ fillRect: vi.fn(), fillText: words } as never);
    Object.assign(HTMLCanvasElement.prototype, { captureStream: () => standIn });
    giveRoom();
    const shows = watching(mara);
    await together({ screens: [shows] });
    const video = picture('Mara').getByLabelText<HTMLVideoElement>('Screen from Mara');
    const track = () => (video.srcObject as unknown as { tracks?: MediaStreamTrack[] }).tracks?.[0];
    arrives('Mara');
    fireEvent(video, new Event('enterpictureinpicture'));
    expect(track()).toBe(shows.track);
    tell({ screens: [{ ...shows, paused: true }] });
    expect(video).toBeInTheDocument();
    expect(video.srcObject).toBe(standIn);
    expect(words).toHaveBeenLastCalledWith('Screen paused', expect.anything(), expect.anything(), expect.anything());
    tell({ screens: [shows], path: 'interrupted' });
    expect(words).toHaveBeenLastCalledWith('Reconnecting the picture…', expect.anything(), expect.anything(), expect.anything());
    expect(stop).toHaveBeenCalledOnce();
    tell({ path: 'direct' });
    expect(track()).toBe(shows.track);
    expect(stop).toHaveBeenCalledTimes(2);
    // Closed during a pause, it does not come back.
    tell({ screens: [{ ...shows, paused: true }] });
    fireEvent(video, new Event('leavepictureinpicture'));
    expect(video).not.toBeInTheDocument();
    expect(stop).toHaveBeenCalledTimes(3);
    expect(picture('Mara').getByText('Screen paused')).toBeVisible();
    Reflect.deleteProperty(HTMLCanvasElement.prototype, 'captureStream');
  });

  it('fills the display with your microphone in reach', async () => {
    await together({ screens: [watching(mara)] });
    const figure = call().getByRole('figure');
    const request = vi.fn(() => Promise.resolve());
    Object.assign(figure, { requestFullscreen: request });
    press(picture('Mara').getByRole('button', { name: 'Full screen' }));
    expect(request).toHaveBeenCalledOnce();
    expect(picture('Mara').queryByRole('button', { name: 'Unmute' })).toBeNull();
    Object.defineProperty(document, 'fullscreenElement', { configurable: true, value: figure });
    fireEvent(document, new Event('fullscreenchange'));
    press(picture('Mara').getByRole('button', { name: 'Unmute' }));
    expect(audio.mute).toHaveBeenCalledExactlyOnceWith(false);
    const exit = vi.fn(() => Promise.resolve());
    Object.assign(document, { exitFullscreen: exit });
    press(picture('Mara').getByRole('button', { name: 'Leave full screen' }));
    expect(exit).toHaveBeenCalledOnce();
  });
});

describe('sharing your own screen', () => {
  it('shows what the others see, and pauses, changes and stops it', async () => {
    await together({ sharing: shared('live', sourceOf({ surface: 'browser', sound: 'on' })) });
    expect(call().getByText('You’re sharing a browser tab, with its sound.')).toBeVisible();
    expect(call().getByText('Everyone in this call can see it.')).toBeVisible();
    expect(call().getByLabelText('What you share')).toHaveProperty('muted', true);
    // It stands for you, so you have no tile beside it.
    expect(within(call().getByRole('list', { name: 'People in the call' })).queryByText('(you)')).toBeNull();
    press(button('Pause'));
    expect(audio.pauseShare).toHaveBeenLastCalledWith(true);
    tell({ sharing: shared('paused') });
    expect(call().getByText('Your screen is paused')).toBeVisible();
    press(button('Resume'));
    expect(audio.pauseShare).toHaveBeenLastCalledWith(false);
    const [stop] = call().getAllByRole('button', { name: 'Stop sharing' });
    press(stop!);
    expect(audio.stopShare).toHaveBeenCalledOnce();
  });

  it('goes on while you choose something else, and tells when that did not work', async () => {
    const running = shared();
    await together({ sharing: running });
    press(button('Change source'));
    const dialog = card('Share something else');
    press(dialog.getByRole('switch', { name: 'Share sound' }));
    expect(audio.shareSound).toHaveBeenLastCalledWith(true);
    press(dialog.getByRole('button', { name: 'Choose a screen' }));
    expect(audio.share).toHaveBeenCalledWith('text', true);
    expect(audio.stopShare).not.toHaveBeenCalled();
    tell({ sharing: { ...running, change: { kind: 'choosing' } } });
    expect(call().getByText('You’re sharing a window, without sound.')).toBeVisible();
    expect(button('Change source')).toHaveAttribute('aria-disabled', 'true');
    tell({ sharing: { ...running, change: { kind: 'taking', source: sourceOf({ surface: 'monitor', label: 'screen:0:0' }) } } });
    expect(call().getByText('Switching to your entire screen…')).toBeVisible();
    tell({ sharing: { ...running, change: { kind: 'refused' } } });
    expect(call().getByText('You’re sharing a window, without sound.')).toBeVisible();
    press(notice('That couldn’t be shared, so nothing changed. Pick something else.').getByRole('button', { name: 'Change source' }));
    expect(card('Share something else').getByRole('switch', { name: 'Share sound' })).toBeChecked();
    // A cancelled picker is no failure.
    tell({ sharing: running });
    expect(call().queryByText(/nothing changed/)).toBeNull();
  });

  it('starts with what your screens are for in the settings, and never with sound by itself', async () => {
    await together();
    act(() => { saveAppSettings({ captureMode: 'motion', captureAudio: true }); });
    press(button('Share screen'));
    expect(card('Share your screen').getByRole('radio', { name: 'Motion' })).toBeChecked();
    expect(card('Share your screen').getByRole('switch', { name: 'Share sound' })).not.toBeChecked();
    press(card('Share your screen').getByRole('button', { name: 'Choose a screen' }));
    expect(audio.share).toHaveBeenLastCalledWith('motion', false);
  });

  it('says that the sound is missing until that was read, and when nobody sees it yet', async () => {
    const words = 'Shared without sound. Change the source, and turn on sound in the browser as well.';
    await together({ sharing: { kind: 'starting', source: sourceOf({ sound: 'missing' }) } });
    expect(call().getByText('Nobody sees it yet.')).toBeVisible();
    expect(call().queryByRole('button', { name: 'Pause' })).toBeNull();
    expect(call().queryByText(words)).toBeNull();
    // Also while you watch someone else, and have no room for more than your picture.
    tell({ sharing: shared('live', sourceOf({ sound: 'missing' })), screens: [watching(mara)] });
    expect(call().getByText(words)).toHaveRole('status');
    press(notice(words).getByRole('button', { name: 'Dismiss' }));
    expect(audio.dismissShare).toHaveBeenCalledOnce();
    press(notice(words).getByRole('button', { name: 'Change source' }));
    expect(card('Share something else').getByRole('button', { name: 'Choose a screen' })).toBeVisible();
    tell({ sharing: shared() });
    expect(call().queryByText(words)).toBeNull();
  });

  it('keeps the wish for sound for the next source, and holds the sound back as soon as the switch is off', async () => {
    await together();
    press(button('Share screen'));
    press(card('Share your screen').getByRole('switch', { name: 'Share sound' }));
    press(card('Share your screen').getByRole('button', { name: 'Choose a screen' }));
    expect(audio.share).toHaveBeenLastCalledWith('text', true);
    tell({ sharing: shared('live', sourceOf({ sound: 'missing' })) });
    press(notice('Shared without sound. Change the source, and turn on sound in the browser as well.').getByRole('button', { name: 'Change source' }));
    expect(card('Share something else').getByRole('switch', { name: 'Share sound' })).toBeChecked();
    press(card('Share something else').getByRole('button', { name: 'Choose a screen' }));
    expect(audio.share).toHaveBeenLastCalledWith('text', true);
    tell({ sharing: shared('live', sourceOf({ sound: 'on' })) });
    press(button('Change source'));
    expect(screen.getByText('Everyone keeps seeing and hearing what you share now until you choose.')).toBeVisible();
    press(card('Share something else').getByRole('switch', { name: 'Share sound' }));
    expect(audio.shareSound).toHaveBeenLastCalledWith(false);
    tell({ sharing: shared('live', sourceOf({ sound: 'off' })) });
    expect(screen.getByText('Everyone keeps seeing what you share now until you choose.')).toBeVisible();
    press(card('Share something else').getByRole('button', { name: 'Cancel' }));
    expect(audio.share).toHaveBeenCalledTimes(2);
    expect(call().getByText('You’re sharing a window, without sound.')).toBeVisible();
    tell({ sharing: shared('paused') });
    press(button('Change source'));
    expect(screen.getByText('Your screen stays paused until you choose.')).toBeVisible();
    expect(card('Share something else').getByRole('switch', { name: 'Share sound' })).not.toBeChecked();
  });

  it('says nothing after a cancelled picker, and gives the focus back', async () => {
    await together();
    const share = button('Share screen');
    act(() => share.focus());
    press(share);
    press(card('Share your screen').getByRole('button', { name: 'Choose a screen' }));
    expect(audio.share).toHaveBeenCalledWith('text', false);
    tell({ sharing: { kind: 'choosing' } });
    expect(button('Cancel sharing')).toBe(share);
    tell({ sharing: { kind: 'idle' } });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(call().queryByRole('alert')).toBeNull();
    expect(call().queryByRole('button', { name: 'Dismiss' })).toBeNull();
    await waitFor(() => expect(button('Share screen')).toHaveFocus());
  });

  it.each([
    ['blocked', 'Your computer blocks screen sharing for this browser. Allow it in the system settings, then try again.'],
    ['failed', 'Your screen couldn’t be shared. Try again or pick another.'],
  ] as const)('says what to do when it %s', async (reason, text) => {
    await together({ sharing: { kind: 'failed', reason } });
    press(notice(text).getByRole('button', { name: 'Dismiss' }));
    expect(audio.dismissShare).toHaveBeenCalledOnce();
    press(notice(text).getByRole('button', { name: 'Share screen' }));
    expect(card('Share your screen').getByRole('button', { name: 'Choose a screen' })).toBeVisible();
  });

  it('is on your own card while you watch someone else', async () => {
    await together({ sharing: shared(), screens: [watching(mara)] });
    expect(call().queryByText(/^You’re sharing a window/)).toBeNull();
    expect(within(tile('Me')).getByLabelText('What you share')).toBeInTheDocument();
    press(within(tile('Me')).getByRole('button', { name: 'Me' }));
    expect(card('Me').getByText('You’re sharing a window, without sound.')).toBeVisible();
    press(card('Me').getByRole('button', { name: 'Pause' }));
    expect(audio.pauseShare).toHaveBeenCalledWith(true);
  });

  it.each([
    ['tile', 976, 683, 'Me'],
    ['face in the bar', 1280, 720, 'Me (you), Muted'],
  ])('says on your own %s whether its sound goes along while you watch someone else', async (_form, width, height, name) => {
    giveRoom(width, height);
    await together({ sharing: shared('live', sourceOf({ sound: 'on' })), screens: [watching(mara)] });
    const me = within(call().getByRole('list', { name: 'People in the call' })).getByRole('button', { name });
    expect(me).toHaveAccessibleDescription('You’re sharing a window, with its sound.');
    tell({ sharing: shared() });
    expect(me).toHaveAccessibleDescription('You’re sharing a window, without sound.');
    tell({ sharing: { kind: 'idle' } });
    expect(me).toBeInTheDocument();
    expect(me).not.toHaveAccessibleDescription();
  });

  it('is one button that says what runs, in the call and in the sidebar', async () => {
    await together({ sharing: shared() });
    for (const place of [panel(), within(call().getByRole('group', { name: 'Call controls' }))]) {
      const share = place.getByRole('button', { name: 'Stop sharing' });
      expect(share).toHaveAccessibleDescription('You’re sharing your screen');
      expect(share).toHaveClass('ui-button--live');
    }
    tell({ sharing: shared('paused') });
    expect(panel().getByRole('button', { name: 'Stop sharing' })).toHaveAccessibleDescription('Your screen is paused');
  });
});

describe('the microphone', () => {
  it.each([
    ['blocked', 'Your browser blocks the microphone. Allow it for this site, then try again.', 'Try again'],
    ['failed', 'Your microphone isn’t working. You can still listen.', 'Try again'],
    ['ended', 'Your microphone was disconnected, so you’re muted.', 'Try again'],
    ['reconnected', 'You’re back, and muted.', 'Unmute'],
  ] as const)('is offered again when it was %s, and stays closed when that is dismissed', async (reason, text, action) => {
    await together({ notice: reason });
    press(notice(text).getByRole('button', { name: action }));
    expect(audio.mute).toHaveBeenLastCalledWith(false);
    press(notice(text).getByRole('button', { name: 'Dismiss' }));
    expect(audio.mute).toHaveBeenLastCalledWith(true);
  });

  it('leads to the devices when the chosen one is gone', async () => {
    await together({ notice: 'missing', input: 'usb', inputs: [{ id: 'built-in', label: 'Built-in' }] });
    press(notice('The microphone you chose isn’t connected, so you’re muted.').getByRole('button', { name: 'Audio settings' }));
    expect(card('Audio settings').getByRole('combobox', { name: 'Microphone' })).toHaveDisplayValue('Not connected');
  });

  it('says it once when a headset took the speakers away as well', async () => {
    const away = { supportsOutput: true, output: 'headset', outputs: [{ id: 'monitor', label: 'Monitor' }] };
    await together({ muted: false, ...away });
    expect(call().getByText('Your speakers are gone. Reconnect them or choose others. Your microphone is still on.')).toBeVisible();
    tell({ muted: true, notice: 'missing', ...away });
    press(notice('The microphone and speakers you chose aren’t connected, so you’re muted and hear nothing.').getByRole('button', { name: 'Audio settings' }));
    expect(card('Audio settings').getAllByRole('combobox')).toHaveLength(2);
    // The one in the bar, and the one beside these words.
    expect(call().getAllByRole('button', { name: 'Audio settings', hidden: true })).toHaveLength(2);
  });

  it('says what a press does, also while the browser asks', async () => {
    await together();
    expect(call().queryByRole('button', { name: 'Mute' })).toBeNull();
    tell({ muted: false });
    press(button('Mute'));
    expect(audio.mute).toHaveBeenLastCalledWith(true);
    vi.useFakeTimers();
    tell({ muted: true, requesting: true });
    expect(button('Unmute')).toBeVisible();
    act(() => { vi.advanceTimersByTime(600); });
    press(button('Cancel opening the microphone'));
    expect(audio.mute).toHaveBeenLastCalledWith(true);
    vi.useRealTimers();
    tell({ requesting: false, notice: 'blocked' });
    expect(button('Try the microphone again')).toBeVisible();
  });

  it('opens while a key or the button is held, and says so', async () => {
    await together({ pushToTalk: true });
    const controls = within(call().getByRole('group', { name: 'Call controls' }));
    expect(controls.getByText(/^Hold/, { selector: 'p' })).toHaveTextContent('Hold V to talk');
    const hold = controls.getByRole('button', { name: 'Hold to talk' });
    fireEvent.keyDown(document.body, { code: 'KeyV', key: 'v' });
    expect(audio.keyDown).toHaveBeenCalledOnce();
    tell({ muted: false });
    expect(controls.getByText('You can be heard')).toBeVisible();
    expect(hold).toHaveClass('ui-button--live');
    fireEvent.keyUp(document.body, { code: 'KeyV', key: 'v' });
    expect(audio.keyUp).toHaveBeenCalled();
    tell({ muted: true });
    expect(hold).not.toHaveClass('ui-button--live');
  });

  it('leaves the key out where a finger holds the button', async () => {
    setMedia(TOUCH);
    await together({ pushToTalk: true });
    const controls = within(call().getByRole('group', { name: 'Call controls' }));
    expect(controls.getByRole('button', { name: 'Hold to talk' })).toBeVisible();
    expect(controls.queryByText('V')).toBeNull();
  });
});

describe('the sound of the call', () => {
  it('waits for a press when the browser holds it back', async () => {
    await together({ playbackBlocked: true });
    press(notice('Your browser is holding back the sound of this call.').getByRole('button', { name: 'Turn on sound' }));
    expect(audio.resumeAudio).toHaveBeenCalledOnce();
  });

  it('is interrupted for a moment without taking anything away', async () => {
    await together({ path: 'interrupted' });
    expect(call().getByText('Reconnecting…')).toBeVisible();
    expect(call().getByText('Nobody can hear you until the connection is back.')).toBeVisible();
    expect(tile('Mara')).toBeVisible();
  });
});

it('stays in the channel of a call that was lost, until it is closed', async () => {
  const { socket } = await join();
  socket.refuse('limitReached');
  expect(call().getByRole('heading', { name: 'Lounge' })).toBeVisible();
  expect(call().getByRole('alert')).toHaveTextContent('This call is full');
  expect(sidebar().getByRole('button', { name: 'general' })).toBeVisible();
  press(call().getByRole('button', { name: 'Try again' }));
  socket.ok(grant());
  await panel().findByText('Connected');
});
