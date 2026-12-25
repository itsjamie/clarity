import { webcrypto } from 'node:crypto';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { openApp, openAt, openGroups, settled, travel } from '@/testing/app';
import { direct, group, GroupsSocket, identity, invitation, mara, member, playProfile, stubServer, you } from '@/testing/groups-server';
import { PHONE, setMedia } from '@/testing/media';
import { press } from '@/testing/press';

const code = 'K7QM4RTX9P';
const link = '/link#' + code;
const primary = btoa('r'.repeat(32));
const uses = 'clarity:groups:primary:' + identity.publicKeyBase64;
const crew = group({ members: [member(you, { role: 'owner' }), member(mara, { name: 'Mara' })] });

const button = (name: string) => screen.getByRole('button', { name });
const heading = (name: string) => screen.findByRole('heading', { level: 2, name });
const field = () => screen.queryByLabelText('Code from the other device');
const type = (value: string) => fireEvent.change(field()!, { target: { value } });
/** The socket that takes the code, up to the answer. */
async function redeems(typed = code) {
  await waitFor(() => expect(GroupsSocket.linking.length).toBeGreaterThan(0));
  const socket = GroupsSocket.linking.at(-1)!;
  await socket.signIn();
  socket.roster();
  expect(socket.commands.at(-1)).toMatchObject({ type: 'redeemDeviceLink', code: typed });
  return socket;
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
  stubServer();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('A link for another device', () => {
  it('gives a new phone its groups with one press, and the name of its person', async () => {
    const { create, rename } = playProfile();
    openApp(link);
    // A screen reader begins with the question, and knows what the buttons answer.
    expect(await heading('Use your groups on this browser?')).toHaveFocus();
    expect(screen.getByRole('form', { name: 'Use your groups on this browser?' })).toContainElement(button('Link this browser'));
    expect(window.location.href).toBe(window.location.origin + '/link');
    expect(screen.getByText('You get the groups and direct messages of the device that shows this code. Only go on if it is yours.')).toBeVisible();
    // It is the same person, so there is nothing to ask.
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(create).not.toHaveBeenCalled();
    expect(GroupsSocket.linking).toHaveLength(0);

    press(button('Link this browser'));
    press(button('Link this browser'));
    expect(button('Link this browser')).toHaveAttribute('aria-busy', 'true');
    const socket = await redeems();
    expect(create).toHaveBeenCalledExactlyOnceWith();
    expect(GroupsSocket.linking).toHaveLength(1);
    socket.ok({ type: 'deviceLinked', publicKey: primary, name: 'Mara' });
    await waitFor(() => expect(window.location.pathname).toBe('/'));
    expect(rename).toHaveBeenCalledExactlyOnceWith('Mara');
    expect(localStorage.getItem(uses)).toBe(primary);
    await waitFor(() => expect(GroupsSocket.last.commands).toHaveLength(0));
    await GroupsSocket.last.signIn();
    expect(GroupsSocket.last.request).toMatchObject({ command: { type: 'list' }, actingFor: primary });
    GroupsSocket.last.roster(crew);
    expect(within(screen.getByRole('navigation', { name: 'Main navigation' })).getByRole('button', { name: 'Weekend crew' })).toBeVisible();
    expect(JSON.stringify([{ ...localStorage }, { ...sessionStorage }, window.history.state])).not.toContain(code);
  });

  it('opens the groups on a phone, where Home does not show them', async () => {
    setMedia(PHONE);
    playProfile();
    openApp(link);
    press(await screen.findByRole('button', { name: 'Link this browser' }));
    (await redeems()).ok({ type: 'deviceLinked', publicKey: primary, name: 'Mara' });
    await waitFor(() => expect(window.location.pathname).toBe('/groups'));
    await waitFor(() => expect(GroupsSocket.last.commands).toHaveLength(0));
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew);
    expect(screen.getByRole('button', { name: /general/ })).toBeVisible();
  });

  it('says what becomes of the groups that are here', async () => {
    const here = () => screen.queryByText(/groups of this browser/);
    const { unmount } = await openAt(link, crew);
    expect(here()).toHaveTextContent('The groups of this browser stay here. You can switch back in Settings.');
    unmount();
    // There is nothing to switch back to.
    const second = await openAt(link, direct(mara, 'incoming'));
    expect(here()).toBeNull();
    second.unmount();
    localStorage.setItem(uses, primary);
    const third = openApp(link);
    const others = 'This browser already uses the groups of another device. A code from a different one replaces them.';
    expect(await screen.findByText(others)).toBeVisible();
    expect(here()).toBeNull();
    // The other device removed this one, so there is nothing to lose.
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(3));
    await GroupsSocket.last.signIn();
    GroupsSocket.last.refuse('forbidden');
    expect(screen.queryByText(others)).toBeNull();
    expect(button('Link this browser')).toBeEnabled();
    third.unmount();
  });

  it('says that it clears what was typed and not sent', async () => {
    const { router } = await openGroups(crew);
    fireEvent.change(screen.getByRole('textbox', { name: 'Message #general' }), { target: { value: 'Half a thought' } });
    await act(() => router.navigate('/link'));
    expect(screen.getByText(/groups of this browser/)).toHaveTextContent('The groups of this browser stay here. You can switch back in Settings. What you were typing is cleared.');
    press(button('Not now'));
    await act(() => router.navigate('/groups'));
    expect(screen.getByRole('textbox', { name: 'Message #general' })).toHaveValue('Half a thought');
  });

  it('never takes the place of an account that was recovered here', async () => {
    localStorage.setItem(uses, 'recovered:' + primary);
    openApp(link);
    expect(await heading('This browser uses an account you recovered')).toHaveFocus();
    expect(screen.queryByRole('button', { name: 'Link this browser' })).toBeNull();
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(1));
    await GroupsSocket.last.signIn();
    GroupsSocket.last.roster(crew);
    expect(screen.queryByRole('button', { name: 'Link this browser' })).toBeNull();
    press(screen.getByRole('link', { name: 'Open Linked devices' }));
    expect(await screen.findByRole('button', { name: 'Use this device’s own groups' })).toBeVisible();
    expect(localStorage.getItem(uses)).toBe('recovered:' + primary);
    cleanup();
    // Another device recovered it after that, so it is lost here already.
    openApp(link);
    await waitFor(() => expect(GroupsSocket.all).toHaveLength(2));
    await GroupsSocket.last.signIn();
    GroupsSocket.last.refuse('forbidden');
    expect(await heading('Use your groups on this browser?')).toBeVisible();
  });

  it('is only a question: nothing changes without an answer', async () => {
    openApp(link);
    await heading('Use your groups on this browser?');
    press(button('Not now'));
    expect(window.location.pathname).toBe('/');
    expect(GroupsSocket.linking).toHaveLength(0);
    cleanup();
    // Someone new has to say who they are before there is a Home.
    playProfile();
    openApp(link);
    await heading('Use your groups on this browser?');
    press(button('Not now'));
    expect(await screen.findByLabelText('Your name')).toBeVisible();
    expect(window.location.pathname).toBe('/onboarding');
  });

  it('forgets the code of someone who turned it down', async () => {
    playProfile();
    openApp(link);
    await heading('Use your groups on this browser?');
    press(button('Not now'));
    // This leads to the page for a code of their own.
    press(await screen.findByRole('link', { name: 'Link this browser' }));
    expect(await heading('Use your groups on this browser')).toBeVisible();
    expect(field()).toHaveFocus();
    expect(button('Link this browser')).toBeDisabled();
  });

  it('offers no way out while it works, because that would not stop it', async () => {
    openApp(link);
    press(await screen.findByRole('button', { name: 'Link this browser' }));
    expect(button('Not now')).toBeDisabled();
    (await redeems()).refuse('unavailable');
    expect(await screen.findByRole('alert')).toHaveTextContent('The server is busy. Try again in a moment.');
    expect(button('Not now')).toBeEnabled();
  });

  it('gives way to another link that opens in the same tab', async () => {
    openApp(link);
    await heading('Use your groups on this browser?');
    await travel(() => { window.location.hash = 'ABCDE-23456'; });
    press(button('Link this browser'));
    await redeems('ABCDE23456');
  });

  it('still works after the page was dropped or loaded again', async () => {
    openApp(link);
    await heading('Use your groups on this browser?');
    cleanup();
    openApp('/link');
    press(button('Link this browser'));
    await redeems();
  });

  it('is of use in another browser where this one keeps no profile', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } }));
    playProfile({ status: 'unsupported' });
    openApp(link);
    expect(await heading('Open this link in another browser')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Link this browser' })).toBeNull();
    press(button('Copy link'));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(window.location.origin + link);
    await settled();
  });
});

describe('A code that links nothing', () => {
  it.each([
    ['invalidInvite', 'This code no longer works', 'Each one works once, for 10 minutes. Make a new one on the other device.'],
    ['invalid', 'This code is from this device', 'Open the link on the device that should get your groups.'],
  ] as const)('makes room for another one after %s', async (error, title, words) => {
    openApp(link);
    press(button('Link this browser'));
    (await redeems()).refuse(error);
    // The button that was pressed is gone.
    expect(await heading(title)).toHaveFocus();
    expect(screen.getByText(words)).toBeVisible();
    press(button('Enter another code'));
    expect(field()).toHaveFocus();
    expect(field()).not.toHaveAccessibleDescription();
    type('abcde 23456');
    press(button('Link this browser'));
    const socket = await redeems('ABCDE23456');
    socket.ok({ type: 'deviceLinked', publicKey: primary });
    await waitFor(() => expect(window.location.pathname).toBe('/'));
  });

  it('does not come back once the server refused it', async () => {
    openApp(link);
    press(button('Link this browser'));
    (await redeems()).refuse('invalidInvite');
    await heading('This code no longer works');
    cleanup();
    openApp('/link');
    expect(await heading('Use your groups on this browser')).toBeVisible();
    expect(field()).toBeVisible();
  });

  it('leaves someone new to say a name, also after the page was loaded again', async () => {
    // The attempt has made a profile already, but it has no name.
    const { create, rename } = playProfile();
    openApp(link);
    await heading('Use your groups on this browser?');
    press(button('Link this browser'));
    (await redeems()).refuse('invalidInvite');
    await heading('This code no longer works');
    cleanup();
    openApp('/');
    await waitFor(() => expect(window.location.pathname).toBe('/onboarding'));
    fireEvent.change(await screen.findByLabelText('Your name'), { target: { value: 'Nora' } });
    press(button('Continue'));
    await waitFor(() => expect(rename).toHaveBeenCalledExactlyOnceWith('Nora'));
    expect(create).toHaveBeenCalledOnce();
  });

  it('says how a computer comes back whose account was recovered elsewhere', async () => {
    openApp(link);
    press(button('Link this browser'));
    (await redeems()).refuse('forbidden');
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The other device recovered the account of this one. Replace your identity in the settings under Profile, then use the code again.');
    expect(button('Link this browser')).toBeEnabled();
  });

  it('can be tried again when the trouble was elsewhere', async () => {
    openApp(link);
    press(button('Link this browser'));
    (await redeems()).refuse('limitReached');
    expect(await screen.findByRole('alert')).toHaveTextContent('The other device is linked with 8 devices already. Remove one there first.');
    press(button('Link this browser'));
    await waitFor(() => expect(GroupsSocket.linking).toHaveLength(2));
    expect(screen.queryByRole('alert')).toBeNull();
    // The answer gets lost, but the code stays good for this browser.
    const socket = await redeems();
    socket.close();
    expect(await screen.findByRole('alert')).toHaveTextContent('The connection was lost on the way. Try again with the same code.');
    press(button('Link this browser'));
    await waitFor(() => expect(GroupsSocket.linking).toHaveLength(3));
    (await redeems()).ok({ type: 'deviceLinked', publicKey: primary });
    await waitFor(() => expect(window.location.pathname).toBe('/'));
  });

  it('says so on a server from before there were codes', async () => {
    GroupsSocket.links = undefined;
    openApp(link);
    press(button('Link this browser'));
    await waitFor(() => expect(GroupsSocket.linking).toHaveLength(1));
    await GroupsSocket.linking[0]!.signIn();
    GroupsSocket.linking[0]!.roster();
    expect(await screen.findByRole('alert')).toHaveTextContent('This server can’t link devices with a code yet. Whoever runs it can update it.');
    expect(GroupsSocket.linking[0]!.commands).toEqual([{ type: 'list' }]);
  });
});

describe('The page without a link', () => {
  it('asks for the code, and says where it is', async () => {
    playProfile();
    openApp('/link');
    expect(await heading('Use your groups on this browser')).toBeVisible();
    expect(screen.getByText('On the device with your groups, open Settings, then Linked devices, and choose “Link a device”.')).toBeVisible();
    expect(field()).toHaveFocus();
    expect(button('Link this browser')).toBeDisabled();
    type('K7QM4-RTX9');
    fireEvent.submit(field()!);
    expect(field()).toHaveAccessibleDescription('That isn’t the whole code. It looks like K7QM4-RTX9P.');
    expect(field()).toBeInvalid();
    type('k7qm4 rtx9p');
    expect(field()).toBeValid();
    fireEvent.submit(field()!);
    (await redeems()).refuse('invalidInvite');
    await waitFor(() => expect(field()).toHaveAccessibleDescription('This code no longer works. Each one works once, for 10 minutes. Make a new one on the other device.'));
    // What was typed stays there to be put right.
    expect(field()).toHaveValue('k7qm4 rtx9p');
    type('k7qm4 rtx9q');
    expect(field()).not.toHaveAccessibleDescription();
  });

  it.each(['/link#', '/link#K7QM4', '/link#' + invitation, '/join/../link#x'])('is what %s opens', async address => {
    openApp(address);
    expect(await heading('Use your groups on this browser')).toBeVisible();
    expect(window.location.hash).toBe('');
  });
});
