import { act, fireEvent, screen, within } from '@testing-library/react';
import { presenceStore } from '@/lib/presence/presence-service';
import { openGroups, pick, settled } from '@/testing/app';
import { call, crew, crewMembers as members, devices, grant, inCall, join, lounge, panel, person, screenOf, shared, sidebar, stubPlayback, tell } from '@/testing/call';
import { dan, GroupsSocket, mara, member, stubServer, you } from '@/testing/groups-server';
import { allowScreenSharing } from '@/testing/media';
import { press } from '@/testing/press';
import { audio } from '@/testing/voice';

vi.mock('@/features/voice/voice-engine', () => import('@/testing/voice'));

const button = (name: string) => screen.getByRole('button', { name });
const wait = (ms: number) => act(() => { vi.advanceTimersByTime(ms); });

beforeEach(() => {
  vi.clearAllMocks();
  stubServer();
  stubPlayback();
});
afterEach(() => {
  Reflect.deleteProperty(navigator, 'mediaDevices');
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it('joins muted in one click, shows the call, and has every control', async () => {
  const { socket } = await inCall();
  expect(audio.start).toHaveBeenCalledWith('ws://' + location.host + '/api/v1/voice', 'secret-token');
  expect(document.body.innerHTML).not.toContain('secret-token');
  expect(audio.mute).not.toHaveBeenCalled();
  const controls = within(call().getByRole('group', { name: 'Call controls' }));
  expect(controls.getAllByRole('button').map(item => item.getAttribute('aria-label'))).toEqual(['Unmute', 'Deafen', 'Audio settings', 'Leave call']);
  press(controls.getByRole('button', { name: 'Unmute' }));
  expect(audio.mute).toHaveBeenCalledWith(false);
  press(controls.getByRole('button', { name: 'Deafen' }));
  expect(audio.deafen).toHaveBeenCalledWith(true);
  press(controls.getByRole('button', { name: 'Leave call' }));
  expect(audio.stop).toHaveBeenCalledOnce();
  expect(socket.request.command).toEqual({ type: 'leaveVoice' });
  socket.roster(crew);
  expect(screen.queryByRole('region', { name: 'Current call' })).toBeNull();
  // The call took the place of the conversation, so leaving goes back to it.
  expect(screen.getByRole('textbox', { name: 'Message #general' })).toBeVisible();
});

it('reopens the selected voice channel after a reload without joining the call', async () => {
  const app = await inCall();
  press(sidebar().getByRole('button', { name: 'Games' }));
  app.socket.ok(grant('d'));
  await panel().findByText('Connected');
  app.unmount();
  audio.start.mockClear();

  const { socket } = await openGroups(crew);
  expect(sidebar().getByRole('button', { current: true })).toHaveAccessibleName('Games');
  expect(screen.getByRole('heading', { name: 'Games' })).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Current call' })).toBeNull();
  expect(socket.commands.some(command => command.type === 'joinVoice')).toBe(false);
  expect(audio.start).not.toHaveBeenCalled();
  press(button('Join call'));
  expect(socket.request.command).toEqual({ type: 'joinVoice', groupId: crew.id, channelId: 'd' });
});

it('shows someone of the call as here on their card, also when they hide from the group', async () => {
  await inCall();
  tell({ participants: [person(you), person(mara)] });
  press(sidebar().getByRole('button', { name: 'Mara' }));
  const card = screen.getByRole('dialog', { name: 'Mara' });
  expect(card).toHaveTextContent('Online');
  expect(card).toHaveTextContent('In Lounge');
  tell({ participants: [person(you)] });
  expect(screen.queryByRole('dialog', { name: 'Mara' })).toBeNull();
});

it('starts a fresh engine in another channel, and ignores the last one', async () => {
  const { socket } = await inCall();
  const stale = audio.change;
  press(sidebar().getByRole('button', { name: 'Games' }));
  expect(audio.stop).toHaveBeenCalledOnce();
  socket.ok(grant('d'));
  await panel().findByText('Connected');
  act(() => stale({ kind: 'failed' }));
  expect(panel().getByText('Connected')).toBeVisible();
  expect(panel().getByText('Games')).toBeVisible();
  expect(audio.start).toHaveBeenCalledTimes(2);
});

it('opens no media when the connection goes while the engine still loads', async () => {
  const { socket } = await join();
  socket.ok(grant());
  act(() => socket.close());
  await vi.dynamicImportSettled();
  expect(audio.start).not.toHaveBeenCalled();
});

it('shows whom the server may show until you join, and then the people of the call', async () => {
  const others = [member(dan, { name: 'Dan', online: true, voiceChannelId: 'c' }), member('clr-GGGG-HHHH', { name: 'Blocked', blocked: true, online: true, voiceChannelId: 'c' }),
    member('clr-JJJJ-KKKK', { name: 'Hidden', voiceChannelId: 'c' })];
  const { socket } = await openGroups({ ...crew, members: [...members, ...others] });
  socket.page([]);
  expect(sidebar().getByText('Dan')).toBeVisible();
  expect(sidebar().queryByText('Blocked')).toBeNull();
  expect(sidebar().queryByText('Hidden')).toBeNull();
  press(sidebar().getByRole('button', { name: 'Lounge' }));
  socket.ok(grant());
  await panel().findByText('Connected');
  tell({ participants: [person(you), person(mara, { muted: false, speaking: true }), person(dan)], sharing: shared('paused'), screens: [screenOf(mara)] });
  expect(sidebar().getByText('Me').closest('.ui-nav-row')).toHaveTextContent('PausedMuted');
  expect(sidebar().getByText('Mara').closest('.ui-nav-row')).toHaveTextContent('LIVE');
  // Joining moves nobody: the call names them in an order of its own.
  const order = () => ['Me', 'Mara', 'Dan'].map(name => sidebar().getByText(name)).every((name, index, all) =>
    index === 0 || !!(all[index - 1]!.compareDocumentPosition(name) & Node.DOCUMENT_POSITION_FOLLOWING));
  expect(order()).toBe(true);
  tell({ participants: [person(dan), person(mara), person(you)] });
  expect(order()).toBe(true);
  // A name and a code from the media server are checked against nothing else.
  expect(call().getByRole('button', { name: 'Watch Mara' })).toBeEnabled();
  act(() => socket.close());
  expect(sidebar().queryByText('Mara')).toBeNull();
});

it('keeps the page and what is typed while the call reconnects, with one word about it', async () => {
  const { socket } = await inCall();
  press(sidebar().getByRole('button', { name: 'general' }));
  if (socket.request.command.type === 'history') socket.page([]);
  const field = screen.getByRole('textbox', { name: 'Message #general' });
  fireEvent.change(field, { target: { value: 'unsent' } });
  vi.useFakeTimers();
  tell({ kind: 'failed' });
  socket.roster(crew);
  expect(screen.getAllByText('Reconnecting…')).toHaveLength(1);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.getByRole('textbox', { name: 'Message #general' })).toBe(field);
  for (let second = 0; second < 61; second++) {
    wait(1_000);
    const { command } = socket.request;
    if (command.type === 'joinVoice') socket.refuse('unavailable');
    else if (command.type === 'history') socket.page([]);
    else socket.roster(crew);
  }
  expect(screen.queryByText('Reconnecting…')).toBeNull();
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  expect(panel().getByRole('alert')).toHaveTextContent('The call was lost. Check your connection, then join again.');
  expect(screen.getByRole('textbox', { name: 'Message #general' })).toBe(field);
  expect(field).toHaveValue('unsent');
  press(panel().getByRole('button', { name: 'Join again' }));
  expect(socket.commands.at(-1)).toEqual({ type: 'joinVoice', ...lounge });
});

it('marks the channel of the call in green only while its sound flows', async () => {
  await inCall();
  const row = () => sidebar().getByRole('button', { name: 'Lounge' }).closest('.ui-nav-row');
  expect(row()).toHaveClass('ui-nav-row--live');
  tell({ path: 'interrupted' });
  expect(panel().getByText('Reconnecting…')).toBeVisible();
  expect(row()).not.toHaveClass('ui-nav-row--live');
  tell({ path: 'direct' });
  expect(row()).toHaveClass('ui-nav-row--live');
});

it('says why a call did not start where the call would be, and offers another try', async () => {
  const { socket } = await join();
  socket.refuse('limitReached');
  expect(sidebar().getByRole('button', { current: true })).toHaveAccessibleName('Lounge');
  expect(call().getByRole('alert')).toHaveTextContent('This call is fullTry again when someone leaves.');
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  press(call().getByRole('button', { name: 'Try again' }));
  expect(socket.request.command).toEqual({ type: 'joinVoice', ...lounge });
  socket.refuse('forbidden');
  expect(call().getByRole('alert')).toHaveTextContent('You can’t join this call');
  press(call().getByRole('button', { name: 'Close' }));
  expect(screen.getByRole('textbox', { name: 'Message #general' })).toBeVisible();
});

it('says that the call is over when someone takes its group away, and goes on from there', async () => {
  const { socket } = await inCall();
  socket.push();
  expect(call().getByRole('alert')).toHaveTextContent('The call endedThe channel is gone, or you no longer have access to it.');
  expect(call().queryByRole('button', { name: 'Join again' })).toBeNull();
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  press(call().getByRole('button', { name: 'Close' }));
  expect(screen.getByRole('heading', { name: 'Add a group' })).toBeVisible();
});

it.each([
  ['Leave Weekend crew?', 'Leave group', 'You also leave its call.', 'leave', 'member'],
  ['Delete Weekend crew?', 'Delete group', 'Your call ends.', 'delete', 'owner'],
] as const)('says at "%s" that the call goes, too, leaves it first and calls that no failure', async (title, name, said, type, role) => {
  const { socket } = await inCall();
  const mine = { ...crew, members: [member(you, { role }), member(mara, { name: 'Mara', role: role === 'owner' ? 'member' : 'owner' })] };
  socket.push(mine);
  const menu = sidebar().getByRole('button', { name: 'Weekend crew' });
  if (type === 'leave') pick(name, menu);
  else {
    pick('Group settings', menu);
    press(button('Overview'));
    press(button(name));
  }
  const question = within(screen.getByRole('dialog', { name: title }));
  expect(question.getByText(new RegExp('^' + said))).toBeVisible();
  press(question.getByRole('button', { name }));
  expect(audio.stop).toHaveBeenCalledOnce();
  expect(socket.request.command).toEqual({ type: 'leaveVoice' });
  socket.roster(mine);
  expect(socket.request.command).toEqual({ type, groupId: 'g' });
  socket.roster();
  await settled();
  expect(screen.queryByText(/The call ended/)).toBeNull();
  expect(screen.queryByRole('region', { name: 'Current call' })).toBeNull();
});

it('asks before switching stops the shared screen', async () => {
  const { socket } = await inCall();
  tell({ sharing: shared() });
  const before = socket.sent.length;
  press(sidebar().getByRole('button', { name: 'Games' }));
  press(within(screen.getByRole('dialog', { name: 'Switch calls?' })).getByRole('button', { name: 'Stay in call' }));
  expect(socket.sent).toHaveLength(before);
  expect(audio.stop).not.toHaveBeenCalled();
  press(sidebar().getByRole('button', { name: 'Games' }));
  press(button('Switch and stop sharing'));
  expect(audio.stop).toHaveBeenCalledOnce();
});

it.each([
  ['closed', 'What you shared was closed, so sharing ended.'],
  ['lost', 'The connection was lost, so sharing ended.'],
] as const)('says that a shared source is %s, and offers a new one', async (kind, words) => {
  devices({ getDisplayMedia: vi.fn() });
  await inCall();
  tell({ sharing: shared() });
  expect(call().getByText('You’re sharing a window, without sound.')).toBeVisible();
  expect(call().queryByRole('button', { name: 'Share screen' })).toBeNull();
  tell({ sharing: { kind } });
  const notice = call().getByText(words).closest<HTMLElement>('.ui-banner')!;
  press(within(notice).getByRole('button', { name: 'Dismiss' }));
  expect(audio.dismissShare).toHaveBeenCalledOnce();
  press(within(notice).getByRole('button', { name: 'Share screen' }));
  press(within(screen.getByRole('dialog', { name: 'Share your screen' })).getByRole('button', { name: 'Choose a screen' }));
  expect(audio.share).toHaveBeenCalledWith('text', false);
});

it('tells a missing device from the system default, which can be chosen', async () => {
  await inCall();
  tell({ input: 'usb-mic', output: 'usb-out', supportsOutput: true });
  const notice = call().getByText('Your speakers are gone. Reconnect them or choose others.').closest<HTMLElement>('.ui-banner')!;
  press(within(notice).getByRole('button', { name: 'Audio settings' }));
  const input = screen.getByRole('combobox', { name: 'Microphone' });
  const output = screen.getByRole('combobox', { name: 'Speakers' });
  expect(input).toHaveDisplayValue('Not connected');
  expect(output).toHaveDisplayValue('Not connected');
  fireEvent.change(input, { target: { value: '' } });
  fireEvent.change(output, { target: { value: '' } });
  expect(audio.selectInput).toHaveBeenCalledWith('');
  expect(audio.selectOutput).toHaveBeenCalledWith('');
});

it('offers what the browser can do to the microphone, and sends nothing during a test', async () => {
  const close = vi.fn(() => Promise.resolve());
  const stop = vi.fn();
  const track = Object.assign(new EventTarget(), { stop, readyState: 'live' });
  const getUserMedia = vi.fn(() => Promise.resolve({ getTracks: () => [track], getAudioTracks: () => [track] }));
  vi.stubGlobal('AudioContext', class {
    resume() { return Promise.resolve(); }
    close = close;
    createMediaStreamSource() { return { connect: vi.fn() }; }
    createAnalyser() { return { fftSize: 64, getFloatTimeDomainData: vi.fn() }; }
  });
  devices({ getUserMedia, getSupportedConstraints: () => ({ noiseSuppression: true, echoCancellation: true }) });
  const { socket } = await inCall();
  press(button('Audio settings'));
  const dialog = within(screen.getByRole('dialog', { name: 'Audio settings' }));
  expect(dialog.queryByRole('switch', { name: 'Automatic volume' })).toBeNull();
  expect(dialog.getByRole('switch', { name: 'Echo cancellation' })).toBeChecked();
  press(dialog.getByRole('switch', { name: 'Noise suppression' }));
  expect(audio.setProcessing).toHaveBeenCalledWith({ noiseSuppression: false, echoCancellation: true, autoGainControl: true });
  expect(getUserMedia).not.toHaveBeenCalled();
  expect(audio.test).not.toHaveBeenCalled();
  const testing = () => dialog.findByText('Say something. Nobody else hears it.');
  press(dialog.getByRole('button', { name: 'Test microphone' }));
  // A screen reader hears it, because the place for it was there before.
  expect(await testing()).toHaveRole('status');
  expect(dialog.queryByText('Shows how loud you are, for 10 seconds.')).toBeNull();
  expect(dialog.getByRole('meter', { name: 'Microphone level' })).toBeVisible();
  expect(getUserMedia).toHaveBeenCalledOnce();
  // The call gives its microphone away for so long, whatever it did with it.
  expect(audio.test).toHaveBeenLastCalledWith(true);
  expect(audio.mute).not.toHaveBeenCalled();
  press(dialog.getByRole('button', { name: 'Stop test' }));
  expect(audio.test).toHaveBeenLastCalledWith(false);
  expect(stop).toHaveBeenCalledOnce();
  expect(close).toHaveBeenCalledOnce();
  // Closing the dialog ends a test, and so does the end of the call.
  press(dialog.getByRole('button', { name: 'Test microphone' }));
  await testing();
  press(dialog.getByRole('button', { name: 'Close' }));
  expect(audio.test).toHaveBeenLastCalledWith(false);
  expect(stop).toHaveBeenCalledTimes(2);
  press(button('Audio settings'));
  press(within(screen.getByRole('dialog', { name: 'Audio settings' })).getByRole('button', { name: 'Test microphone' }));
  await within(screen.getByRole('dialog', { name: 'Audio settings' })).findByText('Say something. Nobody else hears it.');
  act(() => socket.close());
  expect(audio.test).toHaveBeenLastCalledWith(false);
  expect(stop).toHaveBeenCalledTimes(3);
  expect(close).toHaveBeenCalledTimes(3);
});

it('starts a microphone test over with other processing', async () => {
  const stops: ReturnType<typeof vi.fn>[] = [];
  const getUserMedia = vi.fn<(constraints: MediaStreamConstraints) => Promise<unknown>>(() => {
    const stop = vi.fn();
    stops.push(stop);
    const track = Object.assign(new EventTarget(), { stop, readyState: 'live' });
    return Promise.resolve({ getTracks: () => [track], getAudioTracks: () => [track] });
  });
  vi.stubGlobal('AudioContext', class {
    resume() { return Promise.resolve(); }
    close() { return Promise.resolve(); }
    createMediaStreamSource() { return { connect: vi.fn() }; }
    createAnalyser() { return { fftSize: 64, getFloatTimeDomainData: vi.fn() }; }
  });
  devices({ getUserMedia, getSupportedConstraints: () => ({ noiseSuppression: true, echoCancellation: true }) });
  await inCall();
  press(button('Audio settings'));
  const dialog = within(screen.getByRole('dialog', { name: 'Audio settings' }));
  press(dialog.getByRole('button', { name: 'Test microphone' }));
  await dialog.findByText('Say something. Nobody else hears it.');
  press(dialog.getByRole('switch', { name: 'Echo cancellation' }));
  expect(audio.setProcessing).toHaveBeenCalledWith({ noiseSuppression: true, echoCancellation: false, autoGainControl: true });
  expect(stops[0]).toHaveBeenCalledOnce();
  await dialog.findByText('Say something. Nobody else hears it.');
  expect(getUserMedia).toHaveBeenCalledTimes(2);
  expect(getUserMedia.mock.lastCall?.[0].audio).toMatchObject({ noiseSuppression: true, echoCancellation: false });
  expect(stops[1]).not.toHaveBeenCalled();
});

it('goes on while you look at other pages, and is opened or left from there', async () => {
  const { socket } = await inCall();
  for (const control of [
    () => screen.getByRole('link', { name: 'Home' }), () => screen.getByRole('link', { name: 'Friends' }), () => button('Settings'),
  ]) {
    press(control());
    await settled();
    expect(screen.queryByRole('region', { name: 'Call' })).toBeNull();
    expect(panel().getByText('Connected')).toBeVisible();
    press(panel().getByRole('button', { name: 'Unmute' }));
  }
  expect(audio.mute).toHaveBeenCalledTimes(3);
  expect(audio.stop).not.toHaveBeenCalled();
  press(panel().getByRole('button', { name: 'Open the call in Lounge' }));
  await settled();
  expect(call().getByRole('group', { name: 'Call controls' })).toBeVisible();
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  press(panel().getByRole('button', { name: 'Leave call' }));
  expect(audio.stop).toHaveBeenCalledOnce();
  expect(socket.commands.at(-1)).toEqual({ type: 'leaveVoice' });
  expect(window.location.pathname).toBe('/');
  expect(GroupsSocket.all).toHaveLength(1);
});

it('asks before it opens a room, and keeps the link while you stay in the call', async () => {
  const { router } = await inCall();
  fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
  const field = screen.getByRole('combobox', { name: 'Search' });
  const link = window.location.origin + '/r/room?access=public#secret';
  fireEvent.change(field, { target: { value: link } });
  fireEvent.keyDown(field, { key: 'Enter' });
  press(within(await screen.findByRole('dialog', { name: 'Leave the call in Lounge?' })).getByRole('button', { name: 'Stay in call' }));
  expect(router.state.location.pathname).toBe('/groups');
  expect(audio.stop).not.toHaveBeenCalled();
  expect(field).toHaveValue(link);
  expect(field).toHaveFocus();
  tell({ sharing: shared() });
  fireEvent.keyDown(field, { key: 'Enter' });
  expect(await screen.findByText('Joining a room ends your call and stops sharing your screen in it.')).toBeVisible();
  press(screen.getByRole('button', { name: 'Leave and join room' }));
  await vi.waitFor(() => expect(router.state.location.pathname).toBe('/r/room'));
  await vi.waitFor(() => expect(screen.queryByRole('dialog', { name: 'Search' })).toBeNull());
  expect(audio.stop).toHaveBeenCalledOnce();
});

it('asks before it leaves the call for the page that links this browser', async () => {
  const { router } = await inCall();
  const code = 'K7QM4-RTX9P';
  fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
  const field = screen.getByRole('combobox', { name: 'Search' });
  fireEvent.change(field, { target: { value: code } });
  fireEvent.keyDown(field, { key: 'Enter' });
  await screen.findByRole('dialog', { name: 'Leave the call in Lounge?' });
  const question = () => within(screen.getByRole('dialog', { name: 'Leave the call in Lounge?' }));
  expect(question().getByText('Linking this browser ends your call.')).toBeVisible();
  press(question().getByRole('button', { name: 'Stay in call' }));
  expect(router.state.location.pathname).toBe('/groups');
  expect(audio.stop).not.toHaveBeenCalled();
  expect(field).toHaveValue(code);
  // The tab keeps no code that nobody wants to use.
  expect(JSON.stringify({ ...sessionStorage })).not.toContain('K7QM4RTX9P');
  tell({ sharing: shared() });
  fireEvent.keyDown(field, { key: 'Enter' });
  expect(await screen.findByText('Linking this browser ends your call and stops sharing your screen in it.')).toBeVisible();
  press(question().getByRole('button', { name: 'Leave call' }));
  expect(await screen.findByRole('heading', { name: 'Use your groups on this browser?' })).toBeVisible();
  expect(screen.queryByRole('dialog', { name: 'Search' })).toBeNull();
  // The groups stay connected there, so nothing else would have ended it.
  expect(audio.stop).toHaveBeenCalledOnce();
  expect(GroupsSocket.last.commands.at(-1)).toEqual({ type: 'leaveVoice' });
});

it('never goes on behind a page that does not show the call', async () => {
  const { router } = await inCall();
  for (const page of ['/link', '/join']) {
    act(() => { void router.navigate(page); });
    press(within(await screen.findByRole('dialog', { name: 'Leave the call in Lounge?' })).getByRole('button', { name: 'Stay in call' }));
    expect(router.state.location.pathname).toBe('/groups');
  }
  expect(audio.stop).not.toHaveBeenCalled();
});

it('asks before it creates a room, and keeps the form while you stay in the call', async () => {
  devices({ getDisplayMedia: vi.fn() });
  vi.stubGlobal('isSecureContext', true);
  vi.stubGlobal('RTCPeerConnection', class {});
  const server = vi.fn().mockResolvedValue(new Response(JSON.stringify({ message: 'No room is free.' }), { status: 503 }));
  vi.stubGlobal('fetch', server);
  await inCall();
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  press(button('Create a room'));
  const form = within(screen.getByRole('dialog', { name: 'Create a room' }));
  press(form.getByRole('radio', { name: 'Ask me first' }));
  press(form.getByRole('button', { name: 'Create room' }));
  press(within(screen.getByRole('dialog', { name: 'Leave the call in Lounge?' })).getByRole('button', { name: 'Stay in call' }));
  expect(server).not.toHaveBeenCalled();
  expect(audio.stop).not.toHaveBeenCalled();
  expect(form.getByRole('radio', { name: 'Ask me first' })).toBeChecked();
  press(form.getByRole('button', { name: 'Create room' }));
  press(button('Leave and open room'));
  expect(audio.stop).toHaveBeenCalledOnce();
  const [, request] = server.mock.calls[0] as [string, { body: string }];
  expect(JSON.parse(request.body)).toMatchObject({ accessPolicy: 'approvalRequired' });
  expect(await form.findByText('No room is free.')).toBeVisible();
});

it.each([
  ['the only selected friend', false],
  ['one of two selected friends', true],
])('stays in the call when another tab removes %s during confirmation', async (_, both) => {
  allowScreenSharing();
  const server = vi.fn().mockResolvedValue(new Response(JSON.stringify({ message: 'No room is free.' }), { status: 503 }));
  vi.stubGlobal('fetch', server);
  const fromOtherTab = (...codes: string[]) => {
    const key = 'clarity:contacts';
    localStorage.setItem(key, JSON.stringify(codes.map(code => ({
      code, name: code === mara ? 'Mara' : 'Dan', addedAt: 1, confirmed: true,
    }))));
    act(() => { window.dispatchEvent(new StorageEvent('storage', { key, storageArea: localStorage })); });
  };
  onTestFinished(() => fromOtherTab());
  fromOtherTab(mara, dan);
  const { socket } = await inCall();
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  press(button('Create a room'));
  const form = within(screen.getByRole('dialog', { name: 'Create a room' }));
  press(form.getByRole('radio', { name: 'Friends only' }));
  press(both ? form.getByRole('button', { name: 'Select all' }) : form.getByRole('checkbox', { name: /Dan/ }));
  press(form.getByRole('button', { name: 'Create room' }));
  fromOtherTab(mara);
  press(button('Leave and open room'));
  expect(audio.stop).not.toHaveBeenCalled();
  expect(socket.commands).not.toContainEqual({ type: 'leaveVoice' });
  expect(server).not.toHaveBeenCalled();
  expect(form.getByRole('alert')).toHaveTextContent('Your friends list changed. Review who can join and try again.');
  expect(form.queryByRole('checkbox', { name: /Dan/ })).toBeNull();
  const remaining = form.getByRole('checkbox', { name: /Mara/ });
  if (both) expect(remaining).toBeChecked();
  else {
    expect(form.getByRole('button', { name: 'Create room' })).toBeDisabled();
    press(remaining);
  }
  press(form.getByRole('button', { name: 'Create room' }));
  press(button('Leave and open room'));
  expect(audio.stop).toHaveBeenCalledOnce();
  const [, request] = server.mock.calls[0] as [string, { body: string }];
  expect(JSON.parse(request.body)).toMatchObject({ accessPolicy: 'friendsOnly', allowedFriendCodes: [mara] });
  expect(await form.findByText('No room is free.')).toBeVisible();
});

it('leaves your own call to the panel, and tells on Home about the calls of others', async () => {
  vi.spyOn(presenceStore, 'getSnapshot').mockReturnValue({ status: 'ready', selfCode: you, friends: [], requests: [] });
  const { socket } = await inCall();
  const around = [...members, member(dan, { name: 'Dan', online: true, voiceChannelId: 'c' })];
  socket.push({ ...crew, members: around });
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  expect(panel().getByText('Connected')).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Happening now' })).toBeNull();
  expect(screen.getByText(/^Nothing else is going on/)).toBeVisible();
  socket.push({ ...crew, members: around.map(item => item.code === mara ? { ...item, online: true, voiceChannelId: 'd' } : item) });
  const now = within(screen.getByRole('region', { name: 'Happening now' }));
  expect(now.getByText('Mara is in Games')).toBeVisible();
  expect(now.queryByText(/Lounge/)).toBeNull();
  press(now.getByRole('button', { name: 'Join the call in Games' }));
  expect(socket.commands.at(-1)).toEqual({ type: 'joinVoice', groupId: 'g', channelId: 'd' });
});

it('shows a running share in the panel as switched on, not as something dangerous', async () => {
  devices({ getDisplayMedia: vi.fn() });
  await inCall();
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  expect(panel().getByRole('button', { name: 'Share screen' })).toBeVisible();
  tell({ sharing: shared() });
  const share = panel().getByRole('button', { name: 'Stop sharing' });
  expect(share).toHaveAccessibleDescription('You’re sharing your screen');
  expect(share).toHaveClass('ui-button--live');
  tell({ sharing: shared('paused') });
  expect(share).toHaveAccessibleDescription('Your screen is paused');
  press(share);
  expect(audio.stopShare).toHaveBeenCalledOnce();
});

it('puts what the call can do into the search, by what it does next', async () => {
  devices({ getDisplayMedia: vi.fn() });
  await inCall();
  press(screen.getByRole('link', { name: 'Home' }));
  await settled();
  const pick = (query: string, name: string) => {
    fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
    fireEvent.change(screen.getByRole('combobox', { name: 'Search' }), { target: { value: query } });
    press(screen.getAllByRole('option').find(option => option.querySelector('bdi')?.textContent === name)!);
  };
  pick('mute', 'Unmute');
  expect(audio.mute).toHaveBeenLastCalledWith(false);
  tell({ muted: false });
  pick('mute', 'Mute');
  expect(audio.mute).toHaveBeenLastCalledWith(true);
  tell({ sharing: shared() });
  pick('share', 'Stop sharing');
  expect(audio.stopShare).toHaveBeenCalledOnce();
  pick('call', 'Go to the call');
  await settled();
  expect(call().getByRole('group', { name: 'Call controls' })).toBeVisible();
  pick('leave', 'Leave call');
  expect(audio.stop).toHaveBeenCalledOnce();
});

it('ends the call and disconnects when a room takes over, but only after a question', async () => {
  const { router, socket } = await inCall();
  act(() => { void router.navigate('/welcome'); });
  const question = within(await screen.findByRole('dialog', { name: 'Leave the call in Lounge?' }));
  press(question.getByRole('button', { name: 'Stay in call' }));
  expect(router.state.location.pathname).toBe('/groups');
  expect(audio.stop).not.toHaveBeenCalled();
  act(() => { void router.navigate('/welcome'); });
  press(await screen.findByRole('button', { name: 'Leave and open room' }));
  await settled();
  expect(router.state.location.pathname).toBe('/welcome');
  expect(audio.stop).toHaveBeenCalledOnce();
  expect(GroupsSocket.last).toBe(socket);
});
