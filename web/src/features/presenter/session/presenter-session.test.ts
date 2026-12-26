import type {
  ClientMessage,
  PeerSnapshot,
  RoomSnapshot,
  ServerMessage,
  SharingState,
} from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
import { leftRooms, LeftRoomsStore } from '@/lib/rooms/left-rooms';
import { PresenterSession } from './presenter-session';

describe('presenter session', () => {
  const originalSecureContext = Object.getOwnPropertyDescriptor(window, 'isSecureContext');
  const originalMediaDevices = Object.getOwnPropertyDescriptor(navigator, 'mediaDevices');
  let captures: FakeCapture[];
  let session: PresenterSession | null = null;

  beforeEach(() => {
    window.sessionStorage.clear();
    window.localStorage.clear();
    FakeSocket.instances.length = 0;
    FakePeerConnection.instances.length = 0;
    vi.stubGlobal('WebSocket', FakeSocket);
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
    captures = installDisplayCapture();
  });

  afterEach(() => {
    session?.disconnect();
    leftRooms.forget('room');
    vi.restoreAllMocks();
    vi.useRealTimers();
    session = null;
    vi.unstubAllGlobals();
    restoreProperty(window, 'isSecureContext', originalSecureContext);
    restoreProperty(navigator, 'mediaDevices', originalMediaDevices);
  });

  async function openRoom(snapshot: RoomSnapshot): Promise<FakeSocket> {
    session = new PresenterSession('room', 'secret', 'http://localhost/view/room');
    session.connect();
    const socket = latestSocket();
    socket.open();
    socket.receive(authSucceeded(snapshot));
    await vi.waitFor(() => {
      expect(state().connection.kind).toBe('connected');
      expect(Object.keys(state().peerStatuses)).toHaveLength(snapshot.approvedViewers.length);
    });
    return socket;
  }

  /** Waits for the client's reconnect, opens it, and authenticates it. */
  async function reconnect(after: FakeSocket, snapshot: RoomSnapshot): Promise<FakeSocket> {
    const socket = await nextSocket(after);
    socket.open();
    expect(socket.sent[0]?.type).toBe('session:resume');
    socket.receive(authSucceeded(snapshot));
    await vi.waitFor(() => expect(state().connection.kind).toBe('connected'));
    return socket;
  }

  async function startLive(socket: FakeSocket): Promise<FakeCapture> {
    await current().startSharing();
    expect(state().capture.kind).toBe('live');
    socket.receive(sharingStateUpdated('live'));
    return captures.at(-1)!;
  }

  function current(): PresenterSession {
    if (!session) throw new Error('No session is open.');
    return session;
  }

  function state() {
    return current().getSnapshot();
  }

  it('stops live capture and peers on expiry with signaling down', async () => {
    vi.useFakeTimers();
    const socket = await openRoom({ ...room({ approved: ['viewer-1'] }), expiresInSeconds: 3 });
    const capture = await startLive(socket);
    socket.drop();
    await vi.advanceTimersByTimeAsync(3000);
    expect(state().capture).toEqual({ kind: 'ended', reason: 'expired' });
    expect(capture.videoTrack.stop).toHaveBeenCalled();
    expect(FakePeerConnection.instances[0]!.connectionState).toBe('closed');
    expect(latestSocket().readyState).toBe(FakeSocket.CLOSED);
  });

  it('releases live media after a definitive authentication failure', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    const capture = await startLive(socket);
    socket.drop();
    const resume = await nextSocket(socket);
    resume.open();
    resume.receive(authFailed('session_expired'));
    const fresh = latestSocket();
    fresh.open();
    fresh.receive(authFailed('session_expired'));
    expect(state().connection).toEqual({ kind: 'rejected', reason: 'session_expired' });
    expect(capture.videoTrack.stop).toHaveBeenCalled();
    expect(FakePeerConnection.instances[0]!.connectionState).toBe('closed');
    expect(fresh.readyState).toBe(FakeSocket.CLOSED);
  });

  it('ends, rather than failing to connect, when the room closed while it was away', async () => {
    const socket = await openRoom(room({}));
    socket.drop();
    const resume = await nextSocket(socket);
    resume.open();
    resume.receive(authFailed('session_expired'));
    const fresh = latestSocket();
    fresh.open();
    fresh.receive(authFailed('room_closed'));
    expect(state().capture).toEqual({ kind: 'ended', reason: 'closed' });
    expect(state().connection.kind).not.toBe('rejected');
  });

  it('ends the sound with the switch for everyone, also for who comes later, and brings it back', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    const { audioTrack } = await startLive(socket);
    const heard = () => FakePeerConnection.instances.map(({ audioSender }) => audioSender?.track === audioTrack && audioTrack.enabled);
    expect(heard()).toEqual([true]);
    void current().setPreferences({ audioRequested: false });
    expect(heard()).toEqual([false]);
    socket.receive(roomSnapshot(room({ approved: ['viewer-1', 'viewer-2'], sharingState: 'live' })));
    await vi.waitFor(() => expect(heard()).toEqual([false, false]));
    void current().setPreferences({ audioRequested: true });
    expect(heard()).toEqual([true, true]);
    // The browser was asked once.
    expect(captures).toHaveLength(1);
  });

  it.each([
    ['stopSharing', 'idle'],
    ['pauseSharing', 'paused'],
  ] as const)('keeps capture stopped when signaling is down (%s)', async (method, target) => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    const capture = await startLive(socket);
    const peer = FakePeerConnection.instances[0]!;
    expect(peer.videoSender.track).toBe(capture.videoTrack);

    socket.drop();
    await vi.waitFor(() => expect(state().connection.kind).toBe('reconnecting'));
    await current()[method]();

    expect(state().capture).toEqual(target === 'paused' ? { kind: 'paused', by: 'you' } : { kind: 'idle' });
    expect(capture.videoTrack.stop).toHaveBeenCalled();
    expect(peer.videoSender.track).toBeNull();
    expect(state().notices.notice).toBeNull();
    expect(state().sharing).toEqual({ confirmed: 'live', desired: target });

    // The queued state reaches the room on reconnect, and no error is left.
    const resumed = await reconnect(socket, room({ approved: ['viewer-1'], sharingState: 'live' }));
    expect(sharingUpdates(resumed)).toEqual([target]);
    resumed.receive(sharingStateUpdated(target));
    expect(state().sharing).toEqual({ confirmed: target, desired: null });
    expect(state().notices.notice).toBeNull();
  });

  it.each(['live', 'paused'] as const)(
    'tells a %s room that a reloaded presenter has no capture',
    async (sharingState) => {
      const socket = await openRoom(room({ sharingState }));

      expect(state().capture).toEqual({ kind: 'idle' });
      expect(sharingUpdates(socket)).toEqual(['idle']);
    },
  );

  it('re-announces live after a fresh authentication reset the room', async () => {
    const socket = await openRoom(room({}));
    await startLive(socket);

    socket.drop();
    const resume = await nextSocket(socket);
    resume.open();
    resume.receive(authFailed('session_expired'));
    // The rejected resume falls back to the presenter secret.
    const fresh = await nextSocket(resume);
    fresh.open();
    expect(fresh.sent[0]?.type).toBe('auth:presenter');
    fresh.receive(authSucceeded(room({ sharingState: 'idle' })));

    await vi.waitFor(() => expect(sharingUpdates(fresh)).toEqual(['live']));
    expect(state().capture.kind).toBe('live');
  });

  it('keeps sharing live when the reset reaches it after the snapshot', async () => {
    const socket = await openRoom(room({}));
    await startLive(socket);

    socket.drop();
    const resumed = await reconnect(socket, room({ sharingState: 'live' }));
    expect(sharingUpdates(resumed)).toEqual(['live']);
    resumed.receive(sharingStateUpdated('idle', 'server-reset'));
    resumed.receive(sharingStateUpdated('live'));

    expect(state().capture.kind).toBe('live');
    expect(state().sharing).toEqual({ confirmed: 'live', desired: null });
  });

  it('releases a track that ends during sender replacement without announcing live', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    const sender = FakePeerConnection.instances[0]!.videoSender;
    sender.replaceTrack.mockImplementationOnce((track) => {
      sender.track = track;
      track?.stop();
      return Promise.resolve();
    });

    await current().startSharing();

    expect(state().capture.kind).toBe('idle');
    expect(sender.track).toBeNull();
    expect(sharingUpdates(socket)).not.toContain('live');
  });

  it.each(['pauseSharing', 'stopSharing', 'endRoom'] as const)(
    'immediately stops a pending replacement on %s and never passes it to later viewers',
    async (method) => {
      const socket = await openRoom(room({ approved: ['viewer-1', 'viewer-2'] }));
      const previous = await startLive(socket);
      const first = FakePeerConnection.instances[0]!.videoSender;
      const second = FakePeerConnection.instances[1]!.videoSender;
      const started = deferred();
      const gate = deferred();
      first.replaceTrack.mockImplementationOnce(async (track) => {
        first.track = track;
        started.resolve();
        await gate.promise;
      });
      const swapping = current().changeSource();
      await started.promise;
      const pending = captures.at(-1)!;
      expect(first.track).toBe(pending.videoTrack);
      const stopping = current()[method]();
      expect(pending.videoTrack.readyState).toBe('ended');
      expect(previous.videoTrack.readyState).toBe('ended');
      gate.resolve();
      await Promise.all([stopping, swapping]);
      expect(second.replaceTrack).not.toHaveBeenCalledWith(pending.videoTrack);
      expect(state().capture.kind).toBe(
        method === 'endRoom' ? 'ended' : method === 'pauseSharing' ? 'paused' : 'idle',
      );
    },
  );

  it('never shows paused over live video when the echo arrives mid-pause', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    await startLive(socket);
    const sender = FakePeerConnection.instances[0]!.videoSender;
    const gate = deferred();
    sender.replaceTrack.mockImplementationOnce(async (track) => {
      await gate.promise;
      sender.track = track;
    });

    const pausing = current().pauseSharing();
    socket.receive(sharingStateUpdated('paused'));

    expect(state().capture).toEqual({
      kind: 'suspending', op: expect.any(Number) as number, target: { kind: 'paused', by: 'you' },
    });
    expect(state().sharing).toEqual({ confirmed: 'paused', desired: null });
    gate.resolve();
    await pausing;
    expect(state().capture).toEqual({ kind: 'paused', by: 'you' });
  });

  it('remembers that the source ended the share, not the presenter', async () => {
    const socket = await openRoom(room({}));
    const { videoTrack } = await startLive(socket);
    endsByItself(videoTrack);
    await vi.waitFor(() => expect(state().capture).toEqual({ kind: 'paused', by: 'source' }));
  });

  it('goes on without sound when only the sound of a source ends', async () => {
    const socket = await openRoom(room({}));
    const { audioTrack } = await startLive(socket);
    expect(state().capture).toMatchObject({ kind: 'live', settings: { hasAudio: true } });
    endsByItself(audioTrack);
    await vi.waitFor(() => expect(state().capture).toMatchObject({ kind: 'live', settings: { hasAudio: false } }));
  });

  it('says nothing when the presenter closes the browser picker', async () => {
    await openRoom(room({}));
    pickNext(new DOMException('Permission denied', 'NotAllowedError'));
    await current().startSharing();
    expect(state().capture.kind).toBe('idle');
    expect(state().notices.notice).toBeNull();
  });

  it('says what kept a share from starting, and forgets it on the next try', async () => {
    const socket = await openRoom(room({}));
    pickNext(new DOMException('Permission denied by system', 'NotAllowedError'));
    await current().startSharing();
    expect(state().notices.notice).toEqual({ kind: 'capture-error', problem: 'blocked', changing: false });

    await startLive(socket);
    expect(state().notices.notice).toBeNull();
  });

  it('keeps sharing the old source when a new one cannot start', async () => {
    const socket = await openRoom(room({}));
    const capture = await startLive(socket);
    pickNext(new DOMException('Could not start video source', 'NotReadableError'));
    await current().changeSource();
    expect(state().capture).toMatchObject({ kind: 'live', stream: capture.stream, sourceChange: null });
    expect(state().notices.notice).toEqual({ kind: 'capture-error', problem: 'failed', changing: true });
  });

  it('refuses chat that cannot be sent, so the text can stay where it was typed', async () => {
    await openRoom(room({}));
    current().setDisplayName(`  ${'M'.repeat(60)}  `);
    expect(current().sendChat('   ')).toBe(false);
    expect(current().sendChat('x'.repeat(2_001))).toBe(false);
    expect(current().chat.getSnapshot().entries).toEqual([]);
    expect(current().sendChat(' hello ')).toBe(true);
    expect(current().chat.getSnapshot().entries).toMatchObject([{ sender: 'M'.repeat(48), text: 'hello', self: true }]);
    current().endRoom();
    expect(current().sendChat('anyone?')).toBe(false);
  });

  it('restarts a viewer connection that failed while signaling was down', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    const peer = FakePeerConnection.instances[0]!;

    socket.drop();
    await vi.waitFor(() => expect(state().connection.kind).toBe('reconnecting'));
    peer.transitionTo('failed');
    await vi.waitFor(() => expect(state().peerStatuses['viewer-1']?.recovery.kind).toBe('stalled'));

    const resumed = await reconnect(socket, room({ approved: ['viewer-1'] }));
    await vi.waitFor(() => {
      expect(resumed.sent).toContainEqual(expect.objectContaining({
        type: 'signal:offer',
        destinationPeerId: 'viewer-1',
        iceRestart: true,
      }));
    });
    expect(FakePeerConnection.instances).toHaveLength(1);
  });

  it('reports a viewer action made while signaling is down instead of throwing', async () => {
    const socket = await openRoom(room({ pending: ['viewer-2'] }));
    socket.drop();
    await vi.waitFor(() => expect(state().connection.kind).toBe('reconnecting'));

    expect(() => current().approveViewer('viewer-2')).not.toThrow();
    expect(state().notices.notice).toMatchObject({
      kind: 'request-failed',
      action: { kind: 'approve', peerId: 'viewer-2' },
      reason: 'not-connected',
    });
  });

  it('keeps server errors for requests the presenter did not make off the stage', async () => {
    const socket = await openRoom(room({ approved: ['viewer-1'] }));
    socket.receive(serverError('candidate-for-a-gone-viewer', 'internal'));
    expect(state().notices.notice).toBeNull();
  });

  it('ignores a duplicate approve and the error it would have caused', async () => {
    const socket = await openRoom(room({ pending: ['viewer-2'] }));
    current().approveViewer('viewer-2');
    current().approveViewer('viewer-2');
    const approvals = socket.sent.filter((message) => message.type === 'viewer:approve');
    expect(approvals).toHaveLength(1);

    socket.receive(roomSnapshot(room({ approved: ['viewer-2'] })));
    socket.receive(serverError(approvals[0]!.requestId, 'authorization_denied'));
    expect(state().notices.notice).toBeNull();
  });

  it('keeps a picked viewer limit while room events arrive, then follows the room', async () => {
    const socket = await openRoom(room({ pending: ['viewer-2'] }));
    current().setViewerLimit(6);
    const request = socket.sent.find((message) => message.type === 'room:update-capacity');
    expect(request).toMatchObject({ maximumViewers: 6 });
    socket.receive(roomSnapshot(room({ pending: ['viewer-2', 'viewer-3'] })));
    expect(state().viewerLimit).toMatchObject({ kind: 'sending', limit: 6 });

    socket.receive({
      type: 'room:capacity-updated',
      protocolVersion: PROTOCOL_VERSION,
      requestId: request!.requestId,
      serverTimestamp: timestamp,
      maximumViewers: 6,
    });
    expect(state().viewerLimit).toEqual({ kind: 'settled' });
    expect(state().snapshot?.maximumViewers).toBe(6);
  });

  it('says why a viewer limit did not change', async () => {
    const socket = await openRoom(room({}));
    current().setViewerLimit(9);
    const request = socket.sent.find((message) => message.type === 'room:update-capacity');
    socket.receive(serverError(request!.requestId, 'invalid_capacity'));
    expect(state().viewerLimit).toEqual({ kind: 'failed', reason: 'invalid_capacity' });

    socket.drop();
    await vi.waitFor(() => expect(state().connection.kind).toBe('reconnecting'));
    current().setViewerLimit(3);
    expect(state().viewerLimit).toEqual({ kind: 'failed', reason: 'not-connected' });
  });

  it('leaves without closing the room and tells it sharing stopped', async () => {
    const socket = await openRoom(room({}));
    await startLive(socket);
    const updatesBefore = sharingUpdates(socket).length;

    current().leave();

    expect(sharingUpdates(socket).slice(updatesBefore)).toEqual(['idle']);
    expect(socket.sent.map((message) => message.type)).not.toContain('peer:leave');
    expect(socket.sent.map((message) => message.type)).not.toContain('room:close');
  });

  it('leaves a way back for as long as the server waits, until a page runs the room again', async () => {
    const clock = vi.spyOn(Date, 'now').mockReturnValue(1_000);
    await openRoom(room({}));
    expect(leftRooms.getSnapshot()).toEqual([]);

    current().leave();
    const left = [{ kind: 'left', id: 'room', closesAt: 61_000 }];
    expect(leftRooms.getSnapshot()).toEqual(left);
    // Its page goes away a moment later.
    clock.mockReturnValue(1_100);
    current().disconnect();
    expect(leftRooms.getSnapshot()).toEqual(left);

    await openRoom(room({}));
    expect(leftRooms.getSnapshot()).toEqual([]);
  });

  it('counts the time from when the connection was lost, and never past the end of the room', async () => {
    const clock = vi.spyOn(Date, 'now').mockReturnValue(1_000);
    const socket = await openRoom(room({}));
    socket.drop();
    await vi.waitFor(() => expect(state().connection.kind).toBe('reconnecting'));
    clock.mockReturnValue(41_000);
    current().leave();
    expect(leftRooms.getSnapshot()).toEqual([{ kind: 'left', id: 'room', closesAt: 61_000 }]);

    await openRoom({ ...room({}), expiresInSeconds: 30 });
    current().leave();
    expect(leftRooms.getSnapshot()).toEqual([{ kind: 'left', id: 'room', closesAt: 71_000 }]);
  });

  it.each([
    ['closed it', () => current().endRoom()],
    ['hears that it is over', (socket: FakeSocket) => socket.receive({ type: 'room:expired', protocolVersion: PROTOCOL_VERSION, serverTimestamp: timestamp })],
  ])('promises no way back to somebody who %s', async (_, end) => {
    end(await openRoom(room({})));
    current().disconnect();
    expect(leftRooms.getSnapshot()).toEqual([]);
  });

  it('gives the room up when another tab opens it, and can take it back', async () => {
    const socket = await openRoom(room({ approved: ['viewer'] }));
    const capture = await startLive(socket);
    const elsewhere = new LeftRoomsStore();
    elsewhere.enter('room', Date.now() + 3_600_000);
    window.dispatchEvent(new StorageEvent('storage', { key: 'clarity:left-rooms', storageArea: localStorage }));
    expect(state()).toMatchObject({ connection: { kind: 'rejected', reason: 'replaced' }, capture: { kind: 'idle' } });
    expect(capture.videoTrack.readyState).toBe('ended');
    expect(socket.readyState).toBe(FakeSocket.CLOSED);
    // It was not this page that left it.
    current().disconnect();
    expect(elsewhere.getSnapshot()).toEqual([]);

    current().connect();
    latestSocket().open();
    latestSocket().receive(authSucceeded(room({})));
    expect(state().connection.kind).toBe('connected');
    expect(leftRooms.runsElsewhere('room')).toBe(false);
    current().leave();
    expect(leftRooms.getSnapshot()).toHaveLength(1);
  });

  it('promises no way back into a room that refuses you, and changes nothing before it was reached', () => {
    leftRooms.enter('room', Date.now() + 3_600_000);
    leftRooms.leave('room', Date.now() + 60_000);
    session = new PresenterSession('room', 'secret', 'http://localhost/view/room');
    session.connect();
    session.disconnect();
    expect(leftRooms.getSnapshot()).toHaveLength(1);
    session.connect();
    latestSocket().open();
    latestSocket().receive(authFailed('authentication_failed'));
    expect(state().connection).toEqual({ kind: 'rejected', reason: 'authentication_failed' });
    session.disconnect();
    expect(leftRooms.getSnapshot()).toEqual([]);
  });
});

const timestamp = '2026-01-01T00:00:00Z';

function room({
  pending = [],
  approved = [],
  sharingState = 'idle',
}: {
  pending?: string[];
  approved?: string[];
  sharingState?: SharingState;
}): RoomSnapshot {
  return {
    roomId: 'room',
    lifecycle: 'open',
    sharingState,
    accessPolicy: 'approvalRequired',
    maximumViewers: 4,
    expiresAt: '2099-01-01T00:00:00Z',
    expiresInSeconds: 3_600,
    presenterConnected: true,
    pendingViewers: pending.map((peerId) => viewer(peerId, 'pending')),
    approvedViewers: approved.map((peerId) => viewer(peerId, 'approved')),
  };
}

function viewer(peerId: string, viewerState: PeerSnapshot['viewerState']): PeerSnapshot {
  return {
    peerId,
    displayName: peerId,
    role: 'viewer',
    viewerState,
    connected: true,
    joinedAt: timestamp,
    friendCode: null,
  };
}

function authSucceeded(snapshot: RoomSnapshot): ServerMessage {
  return {
    type: 'auth:succeeded',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'auth',
    serverTimestamp: timestamp,
    roomId: 'room',
    peerId: 'presenter',
    role: 'presenter',
    resumeToken: 'resume-token',
    resumeExpiresAt: '2026-01-01T00:01:00Z',
    snapshot,
    iceConfiguration: {
      expiresAt: new Date(Date.now() + 3_600_000).toISOString(),
      iceServers: [],
    },
  };
}

function authFailed(code: 'session_expired' | 'room_closed' | 'authentication_failed'): ServerMessage {
  return {
    type: 'auth:failed',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'resume',
    serverTimestamp: timestamp,
    code,
    message: 'the resumable session has expired',
  };
}

function roomSnapshot(snapshot: RoomSnapshot): ServerMessage {
  return { type: 'room:snapshot', protocolVersion: PROTOCOL_VERSION, serverTimestamp: timestamp, snapshot };
}

function sharingStateUpdated(sharingState: SharingState, requestId = 'echo'): ServerMessage {
  return {
    type: 'room:sharing-state-updated',
    protocolVersion: PROTOCOL_VERSION,
    requestId,
    serverTimestamp: timestamp,
    sharingState,
  };
}

function serverError(
  requestId: string, code: 'internal' | 'authorization_denied' | 'invalid_capacity',
): ServerMessage {
  return {
    type: 'error',
    protocolVersion: PROTOCOL_VERSION,
    requestId,
    serverTimestamp: timestamp,
    code,
    message: code.replace('_', ' '),
  };
}

function sharingUpdates(socket: FakeSocket): SharingState[] {
  return socket.sent.flatMap((message) =>
    message.type === 'room:update-sharing-state' ? [message.sharingState] : [],
  );
}

function latestSocket(): FakeSocket {
  const socket = FakeSocket.instances.at(-1);
  if (!socket) throw new Error('No socket was opened.');
  return socket;
}

async function nextSocket(after: FakeSocket): Promise<FakeSocket> {
  await vi.waitFor(() => expect(latestSocket()).not.toBe(after), { timeout: 3_000 });
  return latestSocket();
}

/** The next answer of the browser's picker is this error. */
function pickNext(error: DOMException): void {
  vi.mocked(navigator.mediaDevices.getDisplayMedia).mockRejectedValueOnce(error);
}

function deferred(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((fulfill) => {
    resolve = fulfill;
  });
  return { promise, resolve };
}

class FakeSocket extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static readonly instances: FakeSocket[] = [];

  public readyState = FakeSocket.CONNECTING;
  public readonly sent: ClientMessage[] = [];

  public constructor(public readonly url: string) {
    super();
    FakeSocket.instances.push(this);
  }

  public open(): void {
    this.readyState = FakeSocket.OPEN;
    this.dispatchEvent(new Event('open'));
  }

  public send(data: string): void {
    this.sent.push(JSON.parse(data) as ClientMessage);
  }

  public receive(message: ServerMessage): void {
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }));
  }

  /** The client closing the socket; like the browser, `close` fires later. */
  public close(): void {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    queueMicrotask(() => this.dispatchEvent(new Event('close')));
  }

  /** The network or server dropping the socket. */
  public drop(): void {
    this.close();
  }
}

interface FakeCapture {
  stream: MediaStream;
  audioTrack: MediaStreamTrack;
  videoTrack: MediaStreamTrack & { stop: ReturnType<typeof vi.fn> };
}

function installDisplayCapture(): FakeCapture[] {
  const captures: FakeCapture[] = [];
  const getDisplayMedia = vi.fn(() => {
    const capture = captureStream();
    captures.push(capture);
    return Promise.resolve(capture.stream);
  });
  Object.defineProperty(window, 'isSecureContext', { configurable: true, value: true });
  Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: { getDisplayMedia } });
  return captures;
}

function captureStream(): FakeCapture {
  const track = {
    id: `video-${Math.random()}`,
    kind: 'video',
    readyState: 'live',
    contentHint: '',
    getSettings: () => ({ width: 2560, height: 1440, frameRate: 30 }),
    addEventListener: vi.fn(),
    stop: vi.fn(() => {
      track.readyState = 'ended';
    }),
  };
  const videoTrack = track as unknown as FakeCapture['videoTrack'];
  const audioTrack = {
    kind: 'audio', readyState: 'live', enabled: true, addEventListener: vi.fn(), stop: vi.fn(),
  } as unknown as MediaStreamTrack;
  const stream = {
    getVideoTracks: () => [videoTrack],
    getAudioTracks: () => [audioTrack],
    getTracks: () => [videoTrack, audioTrack],
  } as unknown as MediaStream;
  return { stream, videoTrack, audioTrack };
}

/** What the browser does when a source, or a part of it, goes away. */
function endsByItself(track: MediaStreamTrack): void {
  const [, ended] = vi.mocked(track.addEventListener).mock.calls.find(([type]) => type === 'ended')!;
  (ended as () => void)();
}

function restoreProperty(
  target: Window | Navigator,
  property: 'isSecureContext' | 'mediaDevices',
  descriptor: PropertyDescriptor | undefined,
): void {
  if (descriptor) {
    Object.defineProperty(target, property, descriptor);
  } else {
    Reflect.deleteProperty(target, property);
  }
}

class FakeSender {
  public track: MediaStreamTrack | null = null;
  readonly replaceTrack = vi.fn<(track: MediaStreamTrack | null) => Promise<void>>((track) => {
    this.track = track;
    return Promise.resolve();
  });
  #parameters = { encodings: [{}] } as RTCRtpSendParameters;

  public getParameters(): RTCRtpSendParameters {
    return { ...this.#parameters, encodings: this.#parameters.encodings.map((encoding) => ({ ...encoding })) };
  }

  public setParameters(parameters: RTCRtpSendParameters): Promise<void> {
    this.#parameters = { ...parameters, encodings: parameters.encodings.map((encoding) => ({ ...encoding })) };
    return Promise.resolve();
  }
}

class FakePeerConnection {
  static readonly instances: FakePeerConnection[] = [];

  readonly videoSender = new FakeSender();
  audioSender: FakeSender | null = null;
  readonly restartIce = vi.fn();
  connectionState: RTCPeerConnectionState = 'new';
  iceConnectionState: RTCIceConnectionState = 'new';
  signalingState: RTCSignalingState = 'stable';
  remoteDescription: RTCSessionDescriptionInit | null = null;
  onicecandidate: ((event: RTCPeerConnectionIceEvent) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  oniceconnectionstatechange: (() => void) | null = null;

  public constructor() {
    FakePeerConnection.instances.push(this);
  }

  public createDataChannel(label: string): RTCDataChannel {
    return { label, readyState: 'connecting', onmessage: null, send: vi.fn() } as unknown as RTCDataChannel;
  }

  public addTransceiver(trackOrKind: MediaStreamTrack | string): RTCRtpTransceiver {
    this.videoSender.track = typeof trackOrKind === 'string' ? null : trackOrKind;
    return { sender: this.videoSender } as unknown as RTCRtpTransceiver;
  }

  public addTrack(track: MediaStreamTrack): RTCRtpSender {
    this.audioSender = new FakeSender();
    this.audioSender.track = track;
    return this.audioSender as unknown as RTCRtpSender;
  }

  public createOffer(): Promise<RTCSessionDescriptionInit> {
    return Promise.resolve({ type: 'offer', sdp: 'v=0' });
  }

  public setLocalDescription(): Promise<void> {
    this.signalingState = 'have-local-offer';
    return Promise.resolve();
  }

  public setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void> {
    this.remoteDescription = description;
    this.signalingState = 'stable';
    return Promise.resolve();
  }

  public addIceCandidate(): Promise<void> {
    return Promise.resolve();
  }

  public getStats(): Promise<RTCStatsReport> {
    return Promise.resolve(new Map() as unknown as RTCStatsReport);
  }

  public close(): void {
    this.connectionState = 'closed';
    this.signalingState = 'closed';
  }

  public transitionTo(state: RTCPeerConnectionState): void {
    this.connectionState = state;
    this.onconnectionstatechange?.();
  }
}
