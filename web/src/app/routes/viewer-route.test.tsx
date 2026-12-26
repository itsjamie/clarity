import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { BrowserRouter, Route, Routes } from 'react-router-dom';

import { ViewerRoom } from '@/features/viewer/components/viewer-room';
import { ViewerSession } from '@/features/viewer/session/viewer-session';
import type { PresenceState } from '@/lib/presence/presence-client';
import { contactsStore, identityStore, presenceStore } from '@/lib/presence/presence-service';
import { stubWindow } from '@/testing/window';

import { ViewerRoute } from './viewer-route';

/** The real page. It also tells what it was given. */
vi.mock('@/features/viewer/components/viewer-room', async (original) => {
  const { ViewerRoom: Room } = await original<{ ViewerRoom: typeof ViewerRoom }>();
  return { ViewerRoom: vi.fn(Room) };
});

/** Where the way out leads is not up to this page. */
vi.mock('./use-room-return', () => ({ useRoomReturn: () => ({ label: 'Back to Home', go: vi.fn() }) }));

const { useDirect } = vi.hoisted(() => ({ useDirect: vi.fn() }));
vi.mock('@/features/groups/session/use-direct', () => ({ useDirect }));

const ROOM = '0190a0b0-0000-7000-8000-000000000001';
const FRIEND = 'clr-ABCD-EFGH';

function open(link: string) {
  window.history.replaceState(null, '', link);
  return render(
    <BrowserRouter>
      <Routes><Route path="/r/:roomId" element={<ViewerRoute />} /></Routes>
    </BrowserRouter>,
  );
}

/** A friend is online, with this room. Returns a way to lose sight of them. */
function friendHosts(name: string) {
  contactsStore.add(FRIEND, name, null);
  let presence: PresenceState = {
    status: 'ready',
    selfCode: 'clr-JKLM-NPQR',
    friends: [{
      code: FRIEND,
      online: true,
      hosting: { roomId: ROOM, viewerUrl: `/r/${ROOM}`, viewerCount: 0, sharingState: 'idle' },
      lastSeenSecondsAgo: null,
    }],
    requests: [],
  };
  const listeners = new Set<() => void>();
  vi.spyOn(presenceStore, 'getSnapshot').mockImplementation(() => presence);
  vi.spyOn(presenceStore, 'subscribe').mockImplementation((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  });
  return () => act(() => {
    presence = { ...presence, friends: [] };
    listeners.forEach((listener) => listener());
  });
}

const heading = () => screen.getByRole('heading', { level: 1 });

describe('the page behind an invite link', () => {
  beforeEach(() => {
    stubWindow({ width: 1280 });
    useDirect.mockReturnValue({ state: undefined, open: undefined });
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    contactsStore.remove(FRIEND);
    window.sessionStorage.clear();
    window.history.replaceState(null, '', '/');
  });

  it('takes the secret out of the address bar', () => {
    open(`/r/${ROOM}#a-secret`);
    expect(screen.getByRole('button', { name: 'Join room' })).toBeInTheDocument();
    expect(window.location.href).not.toContain('a-secret');
  });

  it('starts over when the same link is opened again in this tab', async () => {
    open(`/r/${ROOM}#a-secret`);
    // This browser has no WebRTC, so joining ends at once.
    fireEvent.click(screen.getByRole('button', { name: 'Join room' }));
    expect(screen.getByRole('heading', { name: 'This browser can’t show the screen' })).toBeInTheDocument();

    window.location.hash = '#a-secret';
    await waitFor(() => expect(screen.getByRole('button', { name: 'Join room' })).toBeInTheDocument());
    expect(window.location.href).not.toContain('a-secret');
  });

  it('says that part of the link is missing', () => {
    open(`/r/${ROOM}`);
    expect(screen.getByRole('heading', { name: 'This link is incomplete' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Join room' })).toBeNull();
  });

  it('names the friend whose room it is', () => {
    friendHosts('June');
    open(`/r/${ROOM}#a-secret`);
    expect(heading()).toHaveTextContent('June’s room');
    expect(screen.getByRole('heading', { name: 'Join June’s room' })).toBeInTheDocument();
  });

  it('tells a friend who came into an open room, and nobody else', () => {
    const asked = vi.spyOn(ViewerSession.prototype, 'requestAccess').mockReturnValue();
    vi.spyOn(identityStore, 'getSnapshot').mockReturnValue({ ...identityStore.getSnapshot(), displayName: 'Pim' });
    open(`/r/${ROOM}?access=public#a-secret`).unmount();
    expect(asked).toHaveBeenLastCalledWith(null);
    friendHosts('June');
    open(`/r/${ROOM}?access=public#a-secret`);
    expect(asked).toHaveBeenLastCalledWith('Pim');
  });

  it('calls a friend without a nickname what they call themselves', () => {
    friendHosts('');
    contactsStore.learnName(FRIEND, 'June Park');
    open(`/r/${ROOM}#a-secret`);
    expect(heading()).toHaveTextContent('June Park’s room');
  });

  it('still names the friend once the room is over or the server is out of reach', () => {
    const loseSight = friendHosts('June');
    open(`/r/${ROOM}#a-secret`);
    loseSight();
    expect(heading()).toHaveTextContent('June’s room');
  });

  it.each([['active', true], ['outgoing', false], ['incoming', false]])(
    'with a conversation that is %s, says whether there is a way to write to the host: %s', (state, there) => {
      const write = vi.fn();
      useDirect.mockReturnValue({ state, open: write });
      friendHosts('June');
      open(`/r/${ROOM}#a-secret`);
      expect(useDirect).toHaveBeenLastCalledWith(FRIEND);
      expect(vi.mocked(ViewerRoom).mock.lastCall?.[0].onMessageHost).toBe(there ? write : undefined);
    });

  it('leaves the name out for a friend who has none here', () => {
    friendHosts('');
    open(`/r/${ROOM}#a-secret`);
    expect(heading()).toHaveTextContent('Clarity Share');
    // An empty name would make "Waiting for  to share".
    expect(vi.mocked(ViewerRoom).mock.lastCall?.[0]).toMatchObject({ host: null });
  });
});
