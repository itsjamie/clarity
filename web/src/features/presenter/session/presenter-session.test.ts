import type {
  ClientMessage,
  PeerSnapshot,
  RoomSnapshot,
  ServerMessage,
  SharingState,
} from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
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
    expect(state().capture.kind).toBe('ended');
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
    expect(state().connection.kind).toBe('rejected');
    expect(capture.videoTrack.stop).toHaveBeenCalled();
    expect(FakePeerConnection.instances[0]!.connectionState).toBe('closed');
    expect(fresh.readyState).toBe(FakeSocket.CLOSED);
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

    expect(state().capture).toEqual({ kind: target });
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

    expect(state().capture).toEqual({ kind: 'suspending', op: expect.any(Number) as number, target: 'paused' });
    expect(state().sharing).toEqual({ confirmed: 'paused', desired: null });
    gate.resolve();
    await pausing;
    expect(state().capture).toEqual({ kind: 'paused' });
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

  it('keeps a typed viewer limit while room events arrive, then shows the applied one', async () => {
    const socket = await openRoom(room({ pending: ['viewer-2'] }));
    current().editCapacity('6');
    socket.receive(roomSnapshot(room({ pending: ['viewer-2', 'viewer-3'] })));
    expect(state().capacityDraft).toEqual({ kind: 'editing', value: '6', error: null });

    current().updateCapacity(6);
    const request = socket.sent.find((message) => message.type === 'room:update-capacity');
    expect(state().capacityDraft).toMatchObject({ kind: 'submitting', value: '6' });
    socket.receive({
      type: 'room:capacity-updated',
      protocolVersion: PROTOCOL_VERSION,
      requestId: request!.requestId,
      serverTimestamp: timestamp,
      maximumViewers: 6,
    });
    expect(state().capacityDraft).toEqual({ kind: 'pristine' });
    expect(state().snapshot?.maximumViewers).toBe(6);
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
    resumeExpiresAt: '2099-01-01T00:00:00Z',
    snapshot,
    iceConfiguration: {
      expiresAt: new Date(Date.now() + 3_600_000).toISOString(),
      iceServers: [],
    },
  };
}

function authFailed(code: 'session_expired'): ServerMessage {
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

function serverError(requestId: string, code: 'internal' | 'authorization_denied'): ServerMessage {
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
  const stream = {
    getVideoTracks: () => [videoTrack],
    getAudioTracks: () => [],
    getTracks: () => [videoTrack],
  } as unknown as MediaStream;
  return { stream, videoTrack };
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
    const sender = new FakeSender();
    sender.track = track;
    return sender as unknown as RTCRtpSender;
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
