import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { webcrypto } from 'node:crypto';
import { PAUSE_MS } from '@/features/groups/session/profile-machine';
import { rememberSection } from '@/features/settings/sections';
import type { DeviceLink } from '@/generated/protocol';
import { friendCodeForPublicKey } from '@/lib/identity/friend-code';
import { identityStore } from '@/lib/presence/presence-service';
import { loadAppSettings } from '@/lib/settings/app-settings';
import { openApp, openAt, settled, travel } from '@/testing/app';
import { group, GroupsSocket, identity, invitation, mara, member, stubServer, you } from '@/testing/groups-server';
import { PHONE, setMedia } from '@/testing/media';
import { press } from '@/testing/press';

const stored = 'clarity:groups:primary:' + identity.publicKeyBase64;
/** The names that are really saved. A test puts a fixed identity in front. */
const saved = identityStore.getSnapshot;
const key = (letter: string) => btoa(letter.repeat(32));
const crew = group({ members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })] });

const button = (name: string) => screen.getByRole('button', { name });
const field = (name: string) => screen.getByLabelText<HTMLInputElement>(name);
const type = (name: string, value: string) => fireEvent.change(field(name), { target: { value } });
const dialog = (name: string) => within(screen.getByRole('dialog', { name }));
const heading = () => screen.getByRole('heading', { level: 1 }).textContent;

beforeEach(() => {
  localStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
  stubServer();
});
afterEach(() => {
  setMedia();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Addresses', () => {
  it.each([['#network', 'Server and network'], ['#blocks', 'Privacy'], ['#devices', 'Linked devices'], ['#recovery', 'Account recovery'], ['#server-setup', 'Server and network']])(
    'leads an old link to %s to %s', async (anchor, title) => {
      const { router } = openApp('/settings' + anchor);
      expect(await screen.findByRole('heading', { level: 1, name: title })).toBeVisible();
      expect(router.state.location.pathname + router.state.location.hash).not.toContain('#');
    });

  it('shows the list first on a phone, and Back returns to it', async () => {
    setMedia(PHONE);
    const { router } = await openAt('/settings');
    const list = within(screen.getByRole('navigation', { name: 'Settings' }));
    expect(list.getAllByRole('link').map(item => item.textContent)).toEqual(['Profile', 'Privacy', 'Linked devices', 'Account recovery',
      'Voice and audio', 'Screen sharing', 'Appearance', 'Notifications', 'Server and network']);
    press(list.getByRole('link', { name: 'Screen sharing' }));
    expect(heading()).toBe('Screen sharing');
    expect(screen.queryByRole('navigation', { name: 'Settings' })).toBeNull();
    await travel();
    expect(router.state.location.pathname).toBe('/settings');
    expect(screen.getByRole('navigation', { name: 'Settings' })).toBeVisible();
  });

  it('keeps one step in the history on a wide screen, however many sections you look at', async () => {
    const { router } = await openAt('/friends');
    act(() => { void router.navigate('/settings'); });
    for (const name of ['Privacy', 'Server and network', 'Profile']) press(screen.getByRole('link', { name }));
    expect(heading()).toBe('Profile');
    await travel();
    expect(router.state.location.pathname).toBe('/friends');
  });
});

describe('A browser that can’t keep an identity', () => {
  const rooms = ['Screen sharing', 'Server and network'];
  const links = () => screen.getAllByRole('link').map(link => link.textContent);
  beforeEach(() => {
    rememberSection('profile');
    vi.mocked(identityStore.getSnapshot).mockReturnValue({ ...identity, status: 'unsupported', friendCode: null, publicKeyBase64: null, createdAt: null });
  });

  it('has the settings for rooms, one press from the page for guests, and nothing around them', async () => {
    const { router } = openApp('/welcome');
    press(screen.getByRole('link', { name: 'Settings' }));
    expect(heading()).toBe('Screen sharing');
    expect(links()).toEqual(rooms);
    expect(screen.queryByRole('group', { name: 'You' })).toBeNull();
    press(screen.getByRole('link', { name: 'Server and network' }));
    press(screen.getByRole('switch', { name: 'Always relay through my server' }));
    expect(loadAppSettings().forceRelay).toBe(true);
    await travel(() => press(button('Back')));
    expect(router.state.location.pathname).toBe('/welcome');
  });

  it('leads the address of any other section there, and Back to the page for guests', () => {
    const { router } = openApp('/settings/privacy');
    expect(heading()).toBe('Screen sharing');
    press(button('Back'));
    expect(router.state.location.pathname).toBe('/welcome');
  });

  it('shows the list first on a phone, with Back in place of the tabs', () => {
    setMedia(PHONE);
    const { router } = openApp('/settings/privacy');
    expect(router.state.location.pathname).toBe('/settings');
    expect(links()).toEqual(rooms);
    press(button('Back'));
    expect(router.state.location.pathname).toBe('/welcome');
  });

  it('finds no other settings in the search, and nobody to add', () => {
    openApp('/settings/sharing');
    fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
    const palette = within(screen.getByRole('dialog', { name: 'Search' }));
    const found = () => palette.getAllByRole('option').map(option => option.querySelector('bdi')!.textContent);
    expect(found()).toEqual(['Create a room', 'Join with a link or code', 'Settings']);
    const search = palette.getByRole('combobox', { name: 'Search' });
    expect(search).toHaveAttribute('placeholder', 'Find a command, or paste a link');
    fireEvent.change(search, { target: { value: 'settings' } });
    expect(found()).toEqual(['Settings', ...rooms]);
    fireEvent.change(search, { target: { value: 'friend' } });
    expect(palette.getByText('Look for a command or a setting by its name.')).toBeVisible();
  });
});

describe('Profile', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    identityStore.setDisplayName(identity.displayName);
    identityStore.setDeviceLabel(identity.deviceLabel);
    let names = saved();
    let shown: ReturnType<typeof saved> = identity;
    vi.spyOn(identityStore, 'getSnapshot').mockImplementation(() => {
      if (names !== saved()) {
        names = saved();
        shown = { ...identity, displayName: names.displayName, deviceLabel: names.deviceLabel };
      }
      return shown;
    });
  });
  afterEach(() => vi.useRealTimers());

  it('saves a name with a space once you leave the field, and shares it with your groups', async () => {
    const { socket } = await openAt('/settings/profile', crew);
    type('Display name', 'Mara K ');
    expect(field('Display name')).toHaveValue('Mara K ');
    expect(saved().displayName).toBe('Me');
    fireEvent.blur(field('Display name'));
    expect(field('Display name')).toHaveValue('Mara K');
    expect(saved().displayName).toBe('Mara K');
    act(() => { vi.advanceTimersByTime(PAUSE_MS); });
    expect(socket.request.command).toEqual({ type: 'setProfile', name: 'Mara K' });
  });

  // Groups then forget it, including the copies in bans and blocks.
  it('lets you take your name back', async () => {
    const { socket } = await openAt('/settings/profile', crew);
    type('Display name', '');
    fireEvent.keyDown(field('Display name'), { key: 'Enter' });
    expect(field('Display name')).toHaveValue('');
    expect(saved().displayName).toBe('');
    act(() => { vi.advanceTimersByTime(PAUSE_MS); });
    expect(socket.request.command).toEqual({ type: 'setProfile', name: '' });
  });

  it('keeps a name for this device', async () => {
    await openAt('/settings/profile', crew);
    type('Device name', ' ');
    fireEvent.blur(field('Device name'));
    expect(field('Device name')).toHaveValue('Browser');
    expect(field('Device name')).toHaveAccessibleDescription('Only you see it, under Linked devices.');
    expect(saved().deviceLabel).toBe('Browser');
  });

  it('shows a name that was changed in another tab', async () => {
    await openAt('/settings/profile', crew);
    act(() => { window.dispatchEvent(new StorageEvent('storage', { storageArea: localStorage, key: 'clarity:identity:display-name', newValue: 'Zed' })); });
    expect(field('Display name')).toHaveValue('Zed');
    type('Display name', 'Zed Q');
    fireEvent.blur(field('Display name'));
    expect(saved().displayName).toBe('Zed Q');
  });

  it('says when a name could not be saved, and keeps what was typed', async () => {
    await openAt('/settings/profile', crew);
    const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new DOMException('Full', 'QuotaExceededError'); });
    type('Display name', 'Mara');
    fireEvent.blur(field('Display name'));
    expect(screen.getByRole('alert')).toHaveTextContent(/^This browser couldn’t save the name\./);
    expect(field('Display name')).toHaveValue('Mara');
    // Friends still see the old one.
    expect(saved().displayName).toBe('Me');
    full.mockRestore();
    fireEvent.blur(field('Display name'));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(saved().displayName).toBe('Mara');
  });

  it('says who sees the display name, and copies the friend code', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    await openAt('/settings/profile', crew);
    expect(field('Display name')).toHaveAccessibleDescription('Friends and people in your groups and rooms see this name.');
    press(within(screen.getByRole('main')).getByRole('button', { name: 'Copy friend code' }));
    expect(writeText).toHaveBeenCalledWith(you);
  });
});

describe('Privacy', () => {
  it('shows a device as online only once the server confirmed it', async () => {
    const { socket } = await openAt('/settings/privacy', crew);
    expect(socket.request.command).toEqual({ type: 'listBlocks' });
    socket.ok({ type: 'blocks', codes: [] });
    const toggle = within(screen.getByRole('group', { name: 'Show when I’m online or in a call' })).getByRole('switch', { name: 'Weekend crew' });
    press(toggle);
    expect(socket.request.command).toEqual({ type: 'setPresence', groupId: 'g', visible: true, includeVoice: true });
    expect(toggle).toHaveAttribute('aria-busy', 'true');
    // The answer to an earlier request says nothing about this one.
    socket.answer(socket.request.requestId - 1, { type: 'ok', reply: { type: 'snapshot', groups: [{ ...crew, showPresence: true }] } });
    expect(toggle).not.toBeChecked();
    socket.roster({ ...crew, showPresence: true });
    await settled();
    expect(toggle).toBeChecked();
    expect(toggle).not.toHaveAttribute('aria-busy');
    press(toggle);
    socket.refuse('unavailable');
    await settled();
    expect(toggle).toBeChecked();
    expect(screen.getByRole('alert')).toBeVisible();
  });

  it('never calls someone hidden whom a group still sees online', async () => {
    const calls = { ...crew, voiceEnabled: true, showPresence: true, showVoice: false };
    const { socket } = await openAt('/settings/privacy', calls);
    const toggle = screen.getByRole('switch', { name: 'Weekend crew' });
    expect(toggle).not.toBeChecked();
    expect(toggle).toHaveAccessibleDescription('They see when you’re online, but not your calls.');
    socket.push({ ...calls, showPresence: false });
    expect(toggle).not.toHaveAccessibleDescription();
  });

  it('blocks someone by a friend code written in any way, and unblocks without a group', async () => {
    const { socket } = await openAt('/settings/privacy', crew);
    socket.ok({ type: 'blocks', codes: [] });
    await settled();
    expect(screen.getByText('You haven’t blocked anyone.')).toBeVisible();
    const before = socket.sent.length;
    type('Friend code to block', 'abcd');
    press(button('Block'));
    expect(field('Friend code to block')).toHaveAccessibleDescription(/a whole friend code/);
    expect(field('Friend code to block')).toHaveValue('abcd');
    type('Friend code to block', you);
    expect(field('Friend code to block')).toHaveAccessibleDescription('That is your own code.');
    expect(button('Block')).toBeDisabled();
    type('Friend code to block', 'cccc dddd');
    press(button('Block'));
    // It says what blocking does before it happens.
    expect(dialog('Block Mara?').getByText(/no longer see each other’s status/)).toBeVisible();
    expect(socket.sent).toHaveLength(before);
    press(dialog('Block Mara?').getByRole('button', { name: 'Block Mara' }));
    expect(socket.request.command).toEqual({ type: 'block', code: mara });
    socket.ok({ type: 'blocks', codes: [mara] });
    await settled();
    expect(field('Friend code to block')).toHaveValue('');
    expect(field('Friend code to block')).toHaveFocus();
    type('Friend code to block', mara);
    expect(field('Friend code to block')).toHaveAccessibleDescription('You already blocked them.');
    socket.push();
    expect(screen.queryByLabelText('Friend code to block')).toBeNull();
    // Without a group in common, only the code is left to tell who it is.
    press(button('Unblock ' + mara));
    expect(socket.request.command.type).not.toBe('unblock');
    press(dialog('Unblock ' + mara + '?').getByRole('button', { name: 'Unblock' }));
    expect(socket.commands.at(-1)).toEqual({ type: 'unblock', code: mara });
  });

  it('forgets the list of blocked people when the section closes, and asks again', async () => {
    const { socket } = await openAt('/settings/privacy', crew);
    socket.ok({ type: 'blocks', codes: [mara] });
    expect(button('Unblock Mara')).toBeVisible();
    press(screen.getByRole('link', { name: 'Server and network' }));
    press(screen.getByRole('link', { name: 'Privacy' }));
    expect(screen.queryByRole('button', { name: 'Unblock Mara' })).toBeNull();
    expect(socket.request.command).toEqual({ type: 'listBlocks' });
    socket.refuse('unavailable');
    await settled();
    expect(screen.getByRole('alert')).toHaveTextContent('The server is busy.');
    press(button('Try again'));
    socket.ok({ type: 'blocks', codes: [mara] });
    expect(button('Unblock Mara')).toBeVisible();
  });
});

describe('Voice and audio', () => {
  const headset = [{ kind: 'audioinput', deviceId: 'mic', label: 'Headset' }, { kind: 'audiooutput', deviceId: 'out', label: 'Headset speakers' }];
  const hidden = [{ kind: 'audioinput', deviceId: '', label: '' }, { kind: 'audiooutput', deviceId: '', label: '' }];
  const kept = () => (JSON.parse(localStorage.getItem('clarity:settings') ?? '{}') as { voice?: object }).voice;
  /** What the browser has. Without permission it names no device. */
  const devices = (listed: object[], more = {}) => {
    const mediaDevices = {
      enumerateDevices: vi.fn(() => Promise.resolve(listed)), getUserMedia: vi.fn(),
      getSupportedConstraints: () => ({ echoCancellation: true, noiseSuppression: true, autoGainControl: true }),
      addEventListener: vi.fn(), removeEventListener: vi.fn(), ...more,
    };
    Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: mediaDevices });
    return mediaDevices;
  };
  beforeEach(() => { Object.defineProperty(HTMLAudioElement.prototype, 'setSinkId', { configurable: true, value: vi.fn() }); });
  afterEach(() => {
    Reflect.deleteProperty(HTMLAudioElement.prototype, 'setSinkId');
    Reflect.deleteProperty(navigator, 'mediaDevices');
  });

  it('needs no call, asks for nothing by itself, and keeps what you choose', async () => {
    const media = devices(headset);
    await openAt('/settings/voice', crew);
    const microphone = await screen.findByRole('combobox', { name: 'Microphone' });
    await screen.findByRole('option', { name: 'Headset' });
    fireEvent.change(microphone, { target: { value: 'mic' } });
    fireEvent.change(field('Speakers'), { target: { value: 'out' } });
    press(screen.getByRole('switch', { name: 'Push to talk' }));
    press(screen.getByRole('switch', { name: 'Automatic volume' }));
    expect(microphone).toHaveDisplayValue('Headset');
    expect(screen.getByRole('switch', { name: 'Push to talk' })).toBeChecked();
    expect(kept()).toEqual({ input: 'mic', output: 'out', pushToTalk: true,
      processing: { echoCancellation: true, noiseSuppression: true, autoGainControl: false } });
    expect(media.getUserMedia).not.toHaveBeenCalled();
    expect(screen.queryByRole('button', { name: 'Allow microphone' })).toBeNull();
  });

  it('names the devices once the microphone is allowed, and lets go of it', async () => {
    const stop = vi.fn();
    const media = devices(hidden, { getUserMedia: vi.fn(() => Promise.resolve({ getTracks: () => [{ stop }] })) });
    await openAt('/settings/voice', crew);
    const allow = await screen.findByRole('button', { name: 'Allow microphone' });
    media.enumerateDevices.mockResolvedValue(headset);
    press(allow);
    expect(await screen.findByRole('option', { name: 'Headset' })).toBeInTheDocument();
    expect(media.getUserMedia).toHaveBeenCalledExactlyOnceWith({ audio: true });
    expect(stop).toHaveBeenCalledOnce();
    expect(screen.queryByRole('button', { name: 'Allow microphone' })).toBeNull();
    await waitFor(() => expect(field('Microphone')).toHaveFocus());
  });

  it('says what to do when the browser blocks the microphone', async () => {
    const media = devices(hidden, { getUserMedia: vi.fn(() => Promise.reject(new DOMException('Denied', 'NotAllowedError'))) });
    await openAt('/settings/voice', crew);
    const said = await screen.findByText('Your browser lists them once this site may use the microphone.');
    press(button('Allow microphone'));
    expect(await screen.findByText('Your browser blocks the microphone. Allow it for this site, then try again.')).toBeVisible();
    // A screen reader hears it too, because the place for it was there before.
    expect(said).toHaveRole('status');
    expect(said).toHaveTextContent(/^Your browser blocks the microphone\./);
    press(button('Try again'));
    expect(media.getUserMedia).toHaveBeenCalledTimes(2);
    await settled();
    // The choices that need no permission still work.
    press(screen.getByRole('switch', { name: 'Push to talk' }));
    expect(kept()).toMatchObject({ pushToTalk: true });
  });

  it('tells a screen reader what to do during the microphone test, and leaves out what it is for', async () => {
    devices(headset, { getUserMedia: vi.fn(() => new Promise(() => {})) });
    await openAt('/settings/voice', crew);
    press(await screen.findByRole('button', { name: 'Test microphone' }));
    const said = screen.getByText('Waiting for your browser’s permission…');
    expect(said).toHaveRole('status');
    expect(screen.queryByText('Shows how loud you are, for 10 seconds.')).toBeNull();
    press(button('Stop test'));
    expect(said).toBeInTheDocument();
    expect(said).toBeEmptyDOMElement();
    expect(screen.getByText('Shows how loud you are, for 10 seconds.')).toBeVisible();
  });
});

it('lets GIFs wait for a press, and says when they do that anyway', async () => {
  await openAt('/settings/appearance', crew);
  const play = screen.getByRole('switch', { name: 'Play GIFs by themselves' });
  expect(play).toBeChecked();
  press(play);
  expect(play).not.toBeChecked();
  expect(loadAppSettings().playGifs).toBe(false);
  act(() => setMedia('(prefers-reduced-motion: reduce)'));
  expect(play).toHaveAccessibleDescription('Your system asks for less motion, so they wait for a press either way.');
});

describe('Linked devices', () => {
  const phone = { publicKey: key('p'), name: 'Pixel 9, Chrome' };
  const old = key('o');
  type Device = { publicKey: string; name?: string };
  /** The devices, and what became of the code while it is not over. */
  const told = (link: DeviceLink | undefined, ...devices: Device[]) => ({
    type: 'devices' as const, publicKeys: devices.map(({ publicKey }) => publicKey),
    names: devices.flatMap(({ publicKey, name }) => name ? [{ publicKey, name }] : []), ...(link && { link }),
  });
  const list = (...devices: Device[]) => told(undefined, ...devices);
  const waits = { id: '0f1e' };
  const used = { ...waits, usedBy: phone.publicKey };
  const codeOf = (letter: string) => friendCodeForPublicKey(new TextEncoder().encode(letter.repeat(32)));
  const access = () => within(screen.getByRole('region', { name: 'Devices with access' }));
  const sheet = () => dialog('Link a device');
  const issued = (code = 'K7QM4RTX9P', id = waits.id) => ({ type: 'deviceLinkIssued' as const, id, code, seconds: 600 });

  /** The devices of an account that has groups. */
  async function openDevices(...devices: Device[]) {
    const app = await openAt('/settings/devices', crew);
    expect(app.socket.request.command).toEqual({ type: 'listDevices' });
    app.socket.ok(list(...devices));
    await settled();
    return app;
  }
  const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  function stopClock() {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    onTestFinished(() => { vi.useRealTimers(); });
  }
  /** A server that answers at once: one code after the other, and what it says about the devices. */
  function answer(devices: { now: ReturnType<typeof told> }) {
    const codes = [issued(), issued('23456789AB', '2d3c')];
    GroupsSocket.reply = ({ type: kind }) => kind === 'issueDeviceLink' ? codes.shift()! : kind === 'listDevices' ? devices.now : { type: 'snapshot', groups: [crew] };
  }

  it('names every device, and asks before it locks one out', async () => {
    const { socket } = await openDevices(phone, { publicKey: old });
    expect(access().getByText('This device')).toBeVisible();
    expect(access().getByText('Browser')).toBeVisible();
    expect(await access().findByText('Pixel 9, Chrome')).toBeVisible();
    // The friend code tells two devices with one name apart, and stands in for a name.
    expect(access().getByText(await codeOf('p'))).toBeVisible();
    expect(access().getByRole('button', { name: 'Remove ' + await codeOf('o') })).toBeVisible();
    press(access().getByRole('button', { name: 'Remove Pixel 9, Chrome' }));
    expect(socket.request.command.type).toBe('listDevices');
    const removal = dialog('Remove Pixel 9, Chrome?');
    // The question covers the list, so it tells two devices with one name apart by itself.
    expect(removal.getByText(await codeOf('p'), { exact: false })).toBeVisible();
    press(removal.getByRole('button', { name: 'Remove device' }));
    expect(socket.request.command).toEqual({ type: 'revokeDevice', publicKey: phone.publicKey });
    socket.refuse('unavailable');
    await settled();
    // The question stays open to say why it did not work.
    expect(removal.getByRole('alert')).toBeVisible();
    // Nobody has to see a key here.
    expect(document.body.innerHTML).not.toContain(phone.publicKey);
    expect(document.body.innerHTML).not.toContain(identity.publicKeyBase64);
  });

  it('links a device with a code, and notices by itself when it is there', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    stopClock();
    const { socket } = await openDevices();
    press(button('Link a device'));
    expect(socket.request.command).toEqual({ type: 'issueDeviceLink' });
    expect(sheet().getByText('Making a code')).toBeInTheDocument();
    expect(sheet().getByRole('button', { name: 'Copy link' })).toBeDisabled();
    socket.ok(issued());
    await settled();
    expect(sheet().getByRole('img', { name: 'QR code for linking a device' })).toBeVisible();
    expect(sheet().getByText('K7QM4-RTX9P')).toBeVisible();
    expect(sheet().getAllByRole('listitem').map(item => item.textContent)).toEqual([
      'On a phone, scan this with the camera.',
      'On a computer, open Clarity Share there, go to Settings, Linked devices, and enter the code.',
      'It works once, for 10 minutes.',
    ]);
    expect(sheet().getByText('That device can read your direct messages and do everything you can in your groups. You can remove it here at any time.')).toBeVisible();
    press(sheet().getByRole('button', { name: 'Copy link' }));
    expect(writeText).toHaveBeenCalledWith(window.location.origin + '/link#K7QM4RTX9P');
    const { length } = socket.sent;
    await wait(3_000);
    expect(socket.request.command).toEqual({ type: 'listDevices' });
    // It waits for an answer before it asks again.
    await wait(3_000);
    expect(socket.sent).toHaveLength(length + 1);
    socket.ok(told(waits));
    await settled();
    expect(sheet().getByRole('img')).toBeVisible();
    await wait(3_000);
    socket.ok(told(used, phone));
    await settled();
    expect(sheet().getByRole('status')).toHaveTextContent('Pixel 9, Chrome is linked.');
    expect(sheet().queryByRole('img')).toBeNull();
    expect(sheet().getByRole('button', { name: 'Done' })).toHaveFocus();
    expect(sheet().getByRole('button', { name: 'Done' })).toHaveAccessibleDescription('Pixel 9, Chrome is linked.');
    expect(sheet().queryByText('K7QM4-RTX9P')).toBeNull();
    press(sheet().getByRole('button', { name: 'Done' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(await access().findByText('Pixel 9, Chrome')).toBeVisible();
    // Nobody waits for a device any more.
    const after = socket.sent.length;
    await wait(9_000);
    expect(socket.sent).toHaveLength(after);
  });

  it('looks for the device only while it is in front', async () => {
    stopClock();
    const { socket } = await openDevices();
    press(button('Link a device'));
    socket.ok(issued());
    await settled();
    const { length } = socket.sent;
    const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    await wait(9_000);
    expect(socket.sent).toHaveLength(length);
    // Someone comes back, and has no reason to wait. The groups come first.
    visibility.mockReturnValue('visible');
    act(() => { document.dispatchEvent(new Event('visibilitychange')); });
    expect(socket.request.command).toEqual({ type: 'list' });
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'listDevices' });
    expect(socket.sent).toHaveLength(length + 2);
  });

  it('shows the same code again after closing, and offers a new one once the server says that it is over', async () => {
    stopClock();
    const { socket } = await openDevices(phone);
    const devices = { now: told(waits, phone) };
    answer(devices);
    const asked = () => socket.commands.filter(({ type: kind }) => kind === 'issueDeviceLink').length;
    press(button('Link a device'));
    await wait(0);
    press(sheet().getByRole('button', { name: 'Close' }));
    await wait(3_000);
    press(button('Link a device'));
    expect(sheet().getByText('K7QM4-RTX9P')).toBeVisible();
    await wait(3_000);
    expect(sheet().getByText('K7QM4-RTX9P')).toBeVisible();
    expect(asked()).toBe(1);
    // Ten minutes are over, or the server started again and forgot it.
    devices.now = list(phone);
    await wait(3_000);
    expect(sheet().getByText('This code no longer works.')).toBeVisible();
    expect(sheet().queryByRole('img')).toBeNull();
    expect(sheet().queryByText('K7QM4-RTX9P')).toBeNull();
    expect(sheet().getByRole('button', { name: 'Copy link' })).toBeDisabled();
    press(sheet().getByRole('button', { name: 'New code' }));
    await wait(0);
    expect(sheet().getByText('23456-789AB')).toBeVisible();
    expect(asked()).toBe(2);
  });

  it('offers a new code when another window made the last one worthless', async () => {
    stopClock();
    await openDevices();
    const devices = { now: told(waits) };
    answer(devices);
    press(button('Link a device'));
    await wait(0);
    devices.now = told({ id: 'of another window' });
    await wait(3_000);
    expect(sheet().getByText('This code no longer works.')).toBeVisible();
    expect(sheet().getByRole('button', { name: 'New code' })).toHaveFocus();
  });

  it('lists a device that comes in after the sheet was closed, and then makes a new code for the next one', async () => {
    stopClock();
    const { socket } = await openDevices();
    const devices = { now: told(waits) };
    answer(devices);
    press(button('Link a device'));
    await wait(0);
    press(sheet().getByRole('button', { name: 'Close' }));
    devices.now = told(used, phone);
    await wait(3_000);
    expect(await access().findByText('Pixel 9, Chrome')).toBeVisible();
    // Nobody can come in with that code any more, so nobody asks.
    const { length } = socket.sent;
    await wait(9_000);
    expect(socket.sent).toHaveLength(length);
    press(button('Link a device'));
    await wait(0);
    expect(sheet().getByText('23456-789AB')).toBeVisible();
  });

  it('notices a device that was there before, when it comes in with the code', async () => {
    stopClock();
    await openDevices(phone);
    const devices = { now: told(waits, phone) };
    answer(devices);
    press(button('Link a device'));
    await wait(0);
    devices.now = told(used, phone);
    await wait(3_000);
    expect(sheet().getByRole('status')).toHaveTextContent('Pixel 9, Chrome is linked.');
  });

  it('tells a screen reader what happens to the code, and keeps the keyboard in the sheet', async () => {
    stopClock();
    await openDevices();
    const devices = { now: list() };
    answer(devices);
    press(button('Link a device'));
    const said = sheet().getByText('Making a code');
    expect(said).toHaveRole('status');
    expect(sheet().getByRole('heading', { name: 'Link a device' })).toHaveFocus();
    await wait(0);
    expect(said).toHaveTextContent('The code is ready.');
    await wait(3_000);
    expect(said).toHaveTextContent('This code no longer works.');
    const renew = sheet().getByRole('button', { name: 'New code' });
    expect(renew).toHaveFocus();
    expect(renew).toHaveAccessibleDescription('This code no longer works.');
    press(renew);
    expect(said).toHaveTextContent('Making a code');
    expect(sheet().getByRole('heading', { name: 'Link a device' })).toHaveFocus();
    await wait(0);
    expect(said).toHaveTextContent('The code is ready.');
  });

  it('says why there is no code, and does not mix up two of them', async () => {
    const { socket } = await openDevices();
    press(button('Link a device'));
    // Closed and opened again while the first one is on its way.
    press(sheet().getByRole('button', { name: 'Close' }));
    press(button('Link a device'));
    socket.ok(issued('AAAAABBBBB'));
    await settled();
    expect(screen.queryByText('AAAAA-BBBBB')).toBeNull();
    expect(socket.request.command).toEqual({ type: 'issueDeviceLink' });
    socket.refuse('unavailable');
    await settled();
    expect(sheet().getByText('The server is busy. Try again in a moment.')).toBeVisible();
    press(sheet().getByRole('button', { name: 'Try again' }));
    socket.ok(issued());
    await settled();
    expect(sheet().getByText('K7QM4-RTX9P')).toBeVisible();
  });

  it('stays open through a lost connection, and sees who came in the meantime', async () => {
    let { socket } = await openDevices();
    /** The connection goes, and the browser says that it is back. */
    const lose = async () => {
      act(() => socket.close());
      await settled();
      const words = sheet().queryByRole('button', { name: 'Try again' }) && sheet().getByText(/connection/).textContent;
      act(() => { window.dispatchEvent(new Event('online')); });
      socket = GroupsSocket.last;
      await socket.signIn();
      socket.roster(crew);
      expect(socket.request.command).toEqual({ type: 'listDevices' });
      return words;
    };
    press(button('Link a device'));
    // A new code would replace one that got lost, so there is nothing to check.
    expect(await lose()).toBe('The connection was lost on the way. Try again.');
    socket.ok(list());
    await settled();
    press(sheet().getByRole('button', { name: 'Try again' }));
    expect(socket.request.command).toEqual({ type: 'issueDeviceLink' });
    socket.ok(issued());
    await settled();
    expect(await lose()).toBeNull();
    expect(sheet().getByText('K7QM4-RTX9P')).toBeVisible();
    socket.ok(told(used, phone));
    await settled();
    expect(sheet().getByRole('status')).toHaveTextContent('Pixel 9, Chrome is linked.');
  });

  it('says what to do with as many devices as there can be', async () => {
    await openDevices(...Array.from('abcdefgh', letter => ({ publicKey: key(letter) })));
    expect(button('Link a device')).toBeDisabled();
    expect(screen.getByText('You can’t link more devices')).toBeVisible();
    expect(screen.getByText('This is as many as you can have. Remove one first.')).toBeVisible();
  });

  it('offers nothing with a code on a server that has none', async () => {
    GroupsSocket.links = undefined;
    await openDevices({ publicKey: old });
    expect(screen.getByText('This server can’t link devices with a code yet. Whoever runs it can update it.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Link a device' })).toBeNull();
    expect(screen.queryByLabelText('Code from the other device')).toBeNull();
    // What the server can do still works.
    expect(await access().findByRole('button', { name: 'Remove ' + await codeOf('o') })).toBeEnabled();
  });

  it('tells someone without groups what comes first', async () => {
    await openAt('/settings/devices');
    expect(screen.getByText(/^Use the same groups on more than one device\./)).toHaveTextContent('Once you’re in a group, you can link your other devices here.');
    expect(screen.queryByRole('button', { name: 'Link a device' })).toBeNull();
    expect(field('Code from the other device')).toBeVisible();
  });

  it('goes on with the groups of another device, and returns to its own', async () => {
    const { socket } = await openDevices();
    const primary = key('a');
    const code = 'Code from the other device';
    for (const [value, problem] of [
      ['K7QM4', /isn’t the whole code/], [mara, /This is a friend code/], [invitation, /This is an invitation to a group/],
      ['https://friends.example/link#K7QM4RTX9P', /This code is for friends\.example/],
    ] as const) {
      type(code, value);
      press(button('Link this device'));
      expect(field(code)).toHaveAccessibleDescription(problem);
    }
    expect(GroupsSocket.linking).toHaveLength(0);
    type(code, 'k7qm4 rtx9p');
    press(button('Link this device'));
    await waitFor(() => expect(GroupsSocket.linking).toHaveLength(1));
    const link = GroupsSocket.linking[0]!;
    await link.signIn();
    expect(link.request).toEqual({ requestId: 1, command: { type: 'list' } });
    link.roster();
    expect(link.request.command).toMatchObject({ type: 'redeemDeviceLink', code: 'K7QM4RTX9P', name: 'Browser' });
    // Until the server agrees, everything stays as it is.
    expect(GroupsSocket.all).toHaveLength(1);
    expect(localStorage.getItem(stored)).toBeNull();
    link.refuse('invalidInvite');
    await settled();
    expect(field(code)).toHaveAccessibleDescription(/^This code no longer works\./);
    press(button('Link this device'));
    await waitFor(() => expect(GroupsSocket.linking).toHaveLength(2));
    const again = GroupsSocket.linking[1]!;
    await again.signIn();
    again.roster();
    again.ok({ type: 'deviceLinked', publicKey: primary, name: 'Mara' });
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(2));
    expect(localStorage.getItem(stored)).toBe(primary);
    const linked = GroupsSocket.last;
    await linked.signIn();
    expect(linked.sent[0]).toMatchObject({ publicKey: identity.publicKeyBase64 });
    expect(linked.request).toEqual({ requestId: 1, command: { type: 'list' }, actingFor: primary });
    linked.roster(crew);
    expect(screen.getByText('Uses the groups of another device')).toBeVisible();
    // Only the device that manages the account gets to see the others.
    expect(linked.request).toMatchObject({ actingFor: primary, command: { type: 'listDevices' } });
    linked.refuse('forbidden');
    await settled();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Link a device' })).toBeNull();
    expect(screen.getByText(/Only the other device can link and remove devices/)).toHaveTextContent(
      'Your friends and your online status stay those of this device. Switching ends your call and clears what you were typing.');
    press(button('Use this device’s own groups'));
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(3));
    expect(localStorage.getItem(stored)).toBeNull();
    expect(socket.commands.some(({ type }) => type === 'redeemDeviceLink')).toBe(false);
  });

  it('says when the other device took the groups back, and takes another code', async () => {
    localStorage.setItem(stored, key('a'));
    openApp('/settings/devices');
    await waitFor(() => expect(GroupsSocket.all.at(-1)?.url).toBeDefined());
    await GroupsSocket.last.signIn();
    GroupsSocket.last.refuse('forbidden');
    expect(screen.getByText('The other device removed this one')).toBeVisible();
    expect(field('Code from the other device')).toBeEnabled();
    press(button('Use this device’s own groups'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(localStorage.getItem(stored)).toBeNull();
    await settled();
  });

  it('asks before it leaves a recovered account, because only a recovery code leads back', async () => {
    localStorage.setItem(stored, 'recovered:' + key('a'));
    openApp('/settings/devices');
    await waitFor(() => expect(GroupsSocket.all.at(-1)?.url).toBeDefined());
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew);
    press(button('Use this device’s own groups'));
    const question = () => dialog('Use this device’s own groups?');
    expect(question().getByText('Only a recovery code brings the recovered account back to this device. If you don’t have one, make it first under Account recovery.')).toBeVisible();
    press(question().getByRole('button', { name: 'Cancel' }));
    expect(localStorage.getItem(stored)).toBe('recovered:' + key('a'));
    press(button('Use this device’s own groups'));
    press(question().getByRole('button', { name: 'Use own groups' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(localStorage.getItem(stored)).toBeNull();
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(2));
  });

  it('says how this device comes back when another one recovered its account', async () => {
    openApp('/settings/devices');
    await waitFor(() => expect(GroupsSocket.all.at(-1)?.url).toBeDefined());
    await GroupsSocket.last.signIn();
    GroupsSocket.last.refuse('forbidden');
    expect(screen.getByText('This device can’t open its own groups any more')).toBeVisible();
    expect(screen.getByText('Another device recovered its account. Before you link this one to it, replace your identity under Profile.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Use this device’s own groups' })).toBeNull();
    expect(field('Code from the other device')).toBeEnabled();
  });

  it('manages an account again that was entered by hand, once the server says so', async () => {
    localStorage.setItem(stored, key('a'));
    openApp('/settings/devices');
    await waitFor(() => expect(GroupsSocket.all.at(-1)?.url).toBeDefined());
    const socket = GroupsSocket.last;
    await socket.signIn();
    socket.roster(crew);
    expect(socket.request.command).toEqual({ type: 'listDevices' });
    socket.ok(list());
    await settled();
    expect(screen.getByText('Uses the account you recovered')).toBeVisible();
    expect(button('Link a device')).toBeEnabled();
    expect(localStorage.getItem(stored)).toBe('recovered:' + key('a'));
    // The same connection goes on.
    expect(GroupsSocket.last).toBe(socket);
  });
});

describe('Recovery', () => {
  it.each([true, false])('moves to a recovered account, also where nothing can be stored (writable: %s)', async writable => {
    const { socket } = await openAt('/settings/recovery');
    if (!writable) vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new DOMException('Storage full', 'QuotaExceededError'); });
    const primary = key('r');
    const token = 'a'.repeat(64);
    const before = socket.sent.length;
    const saved = 'Recovery code you saved';
    expect(field(saved)).toHaveAttribute('type', 'password');
    type(saved, token);
    press(button('Show what you type'));
    expect(field(saved)).toHaveAttribute('type', 'text');
    press(button('Hide what you type'));
    press(button('Recover'));
    press(dialog('Recover this account?').getByRole('button', { name: 'Cancel' }));
    expect(socket.sent).toHaveLength(before);
    expect(field(saved)).toHaveValue('');
    expect(field(saved)).toHaveFocus();
    type(saved, token);
    press(button('Recover'));
    press(button('Recover account'));
    expect(socket.request.command).toEqual({ type: 'recover', token });
    socket.ok({ type: 'recovered', publicKey: primary });
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(2));
    expect(localStorage.getItem(stored)).toBe(writable ? 'recovered:' + primary : null);
    expect(screen.queryAllByText(/could not|couldn’t/i)).toHaveLength(writable ? 0 : 1);
    expect(document.body.innerHTML).not.toContain(token);
    const next = GroupsSocket.last;
    await next.signIn();
    expect(next.request).toMatchObject({ actingFor: primary });
    next.roster(crew);
    // Whoever recovered the account manages it from here.
    expect(screen.getByText(/You have the account back/)).toBeVisible();
    press(button('Make a new code'));
    press(button('Make new code'));
    expect(next.request).toMatchObject({ actingFor: primary, command: { type: 'issueRecovery' } });
    next.ok({ type: 'recoveryIssued', token: 'new-code' });
    await settled();
    expect(screen.getByText('new-code')).toBeVisible();
    // Other devices enter the account, not the key of this one.
    expect(within(screen.getByRole('group', { name: 'Account code' })).getByText(primary)).toBeVisible();
    press(button('I saved them'));
    expect(screen.queryByText('new-code')).toBeNull();
    expect(button('Make a new code')).toBeEnabled();
  });

  it('takes the account code where recovering was cut off', async () => {
    const { socket } = await openAt('/settings/recovery');
    const { length } = socket.sent;
    const primary = key('r');
    type('Recovery code you saved', primary);
    press(button('Recover'));
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(2));
    // The account has moved already, so there is nothing to ask and nothing to use up.
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(socket.sent).toHaveLength(length);
    const next = GroupsSocket.last;
    await next.signIn();
    expect(next.request).toMatchObject({ actingFor: primary });
    next.roster(crew);
    expect(next.request.command).toEqual({ type: 'listDevices' });
    next.ok({ type: 'devices', publicKeys: [] });
    await settled();
    expect(localStorage.getItem(stored)).toBe('recovered:' + primary);
    expect(button('Make a new code')).toBeEnabled();
  });

  it('leaves recovery to the device that the groups belong to', async () => {
    localStorage.setItem(stored, key('a'));
    openApp('/settings/recovery');
    await waitFor(() => expect(GroupsSocket.all.at(-1)?.url).toBeDefined());
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew);
    GroupsSocket.last.refuse('forbidden');
    await settled();
    expect(screen.getByText('Only the device these groups belong to can make one.')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Make a new code' })).toBeNull();
    expect(screen.queryByLabelText('Recovery code you saved')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('goes on with copying a new recovery code, and hides it when you leave the section', async () => {
    const { socket } = await openAt('/settings/recovery', crew);
    press(button('Make a new code'));
    press(button('Make new code'));
    socket.ok({ type: 'recoveryIssued', token: 'new-code' });
    await settled();
    expect(screen.getByText('new-code')).toBeVisible();
    expect(button('Copy recovery code')).toHaveFocus();
    press(screen.getByRole('link', { name: 'Server and network' }));
    press(screen.getByRole('link', { name: 'Account recovery' }));
    expect(screen.queryByText('new-code')).toBeNull();
  });

  it('forgets a recovery code that comes after you left the section', async () => {
    const { router, socket } = await openAt('/settings/recovery', crew);
    press(button('Make a new code'));
    press(button('Make new code'));
    act(() => { void router.navigate('/settings/server'); });
    socket.ok({ type: 'recoveryIssued', token: 'new-code' });
    await settled();
    press(screen.getByRole('link', { name: 'Account recovery' }));
    expect(button('Make a new code')).toBeVisible();
    expect(screen.queryByText('new-code')).toBeNull();
  });
});
