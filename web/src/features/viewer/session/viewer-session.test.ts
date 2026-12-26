import type { PeerSnapshot, RoomSnapshot, ServerMessage, ViewerState } from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
import { NAME_NOT_SAVED } from './name-editor-machine';
import { ViewerSession } from './viewer-session';

const identity = vi.hoisted(() => {
  const snapshot: { status: string; publicKeyBase64?: string } = { status: 'absent' };
  return { snapshot };
});

vi.mock('@/lib/presence/presence-service', () => ({
  identityStore: {
    load: () => Promise.resolve(),
    getSnapshot: () => identity.snapshot,
    sign: () => Promise.resolve(new Uint8Array([1, 2, 3])),
  },
}));

const NOW = '2026-01-01T00:00:00Z';
const SELF = 'viewer-1';
const PRESENTER = 'presenter-1';

describe('viewer session', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    identity.snapshot = { status: 'absent' };
    window.sessionStorage.clear();
    FakeWebSocket.instances.length = 0;
    FakePeerConnection.instances.length = 0;
    vi.stubGlobal('WebSocket', FakeWebSocket);
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
    vi.stubGlobal('MediaStream', FakeMediaStream);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('keeps the session when the server rejects a routed signal while the presenter is away', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().emitCandidate();
    const answer = socket.sentOfType('signal:answer');
    const candidate = socket.sentOfType('signal:ice-candidate');

    socket.receive(error(answer.requestId as string, 'invalid_destination'));
    socket.receive(error(candidate.requestId as string, 'invalid_destination'));

    expect(session.getSnapshot().phase).toMatchObject({ kind: 'admitted', media: 'negotiating' });
    expect(socket.readyState).toBe(FakeWebSocket.OPEN);
    session.disconnect();
  });

  it('stays live when sharing starts with a re-offer on a connected peer', async () => {
    const { session, socket } = joined({ sharingState: 'idle' });
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');

    socket.receive(sharingUpdated('live'));
    socket.receive(offer('111', 3));
    await flush();

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(session.getSnapshot().phase).toEqual({
      kind: 'admitted',
      media: 'connected',
      presenter: 'online',
      sharing: 'live',
      reconnecting: false,
    });
    session.disconnect();
  });

  it('rides out the sharing reset of a fresh presenter authentication without touching media', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');
    socket.receive({ type: 'presenter:disconnected', protocolVersion: PROTOCOL_VERSION, serverTimestamp: NOW });

    // The server resets sharing on a fresh presenter auth, then the presenter
    // announces again that it is sharing.
    socket.receive({ ...sharingUpdated('idle'), requestId: 'presenter-authenticated' } as ServerMessage);
    expect(session.getSnapshot().phase).toMatchObject({ media: 'connected', sharing: 'idle' });
    socket.receive({ type: 'presenter:resumed', protocolVersion: PROTOCOL_VERSION, serverTimestamp: NOW });
    socket.receive(sharingUpdated('live'));

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(FakePeerConnection.latest().connectionState).toBe('connected');
    expect(session.getSnapshot().phase).toEqual({
      kind: 'admitted',
      media: 'connected',
      presenter: 'online',
      sharing: 'live',
      reconnecting: false,
    });
    session.disconnect();
  });

  it('answers a rebuilt presenter connection on a fresh connection and recovers', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    const first = FakePeerConnection.latest();
    first.setState('connected');
    first.setState('failed');

    socket.receive(offer('222'));
    await flush();
    const rebuilt = FakePeerConnection.latest();

    expect(rebuilt).not.toBe(first);
    expect(first.connectionState).toBe('closed');
    expect(session.getSnapshot().phase).toMatchObject({ media: 'recovering' });
    rebuilt.setState('connecting');
    rebuilt.setState('connected');
    expect(session.getSnapshot().phase).toMatchObject({ media: 'connected' });
    session.disconnect();
  });

  it('asks for a new offer when the browser closed its connection but not its socket', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');

    FakePeerConnection.latest().closeByBrowser();
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'admitted', media: 'recovering' });
    await vi.advanceTimersByTimeAsync(0);

    const resumed = FakeWebSocket.latest();
    expect(resumed).not.toBe(socket);
    expect(socket.closed).toBe(true);
    resumed.open();
    expect(resumed.sentOfType('session:resume')).toMatchObject({ needsOffer: true });
    resumed.receive(authSucceeded());
    resumed.receive(offer('222'));
    await flush();
    FakePeerConnection.latest().setState('connected');

    expect(FakePeerConnection.instances).toHaveLength(2);
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'admitted', media: 'connected', reconnecting: false });
    session.disconnect();
  });

  it('asks for a new offer with the next resume when the socket is gone as well', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');

    socket.drop();
    FakePeerConnection.latest().closeByBrowser();
    await vi.advanceTimersByTimeAsync(1_000);

    expect(FakeWebSocket.instances).toHaveLength(2);
    FakeWebSocket.latest().open();
    expect(FakeWebSocket.latest().sentOfType('session:resume')).toMatchObject({ needsOffer: true });
    session.disconnect();
  });

  it('clears the presenter banner from the snapshot when presenter:resumed was missed', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');
    socket.receive({ type: 'presenter:disconnected', protocolVersion: PROTOCOL_VERSION, serverTimestamp: NOW });
    expect(session.getSnapshot().phase).toMatchObject({ presenter: 'offline' });

    // This viewer's own socket drops; the presenter resumes meanwhile.
    socket.drop();
    expect(session.getSnapshot().phase).toMatchObject({ reconnecting: true });
    await vi.advanceTimersByTimeAsync(1_000);
    const resumed = FakeWebSocket.latest();
    resumed.open();
    expect(resumed.sentOfType('session:resume')).toBeDefined();
    resumed.receive(authSucceeded({ presenterConnected: true }));

    expect(session.getSnapshot().phase).toMatchObject({
      presenter: 'online',
      media: 'connected',
      reconnecting: false,
    });
    // Auto-recovery is no longer disabled by a stale presenter flag.
    FakePeerConnection.latest().setState('failed');
    await vi.advanceTimersByTimeAsync(0);
    expect(resumed.sentOfType('signal:ice-restart')).toMatchObject({ destinationPeerId: PRESENTER });
    session.disconnect();
  });

  it('ends for good: closes media and signaling, and never reconnects', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();

    socket.receive(viewerEvent('viewer:kicked', SELF, 'kick-1'));

    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'kicked' });
    expect(session.getSnapshot().stream).toBeNull();
    expect(socket.closed).toBe(true);
    expect(FakePeerConnection.latest().connectionState).toBe('closed');
    socket.receive({ type: 'room:closed', protocolVersion: PROTOCOL_VERSION, serverTimestamp: NOW });
    socket.drop();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(FakeWebSocket.instances).toHaveLength(1);
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'kicked' });
  });

  it('ends as expired, not rejected, when the server expires a pending request', () => {
    const { session, socket } = joined({}, 'pending');
    socket.receive(viewerEvent('viewer:rejected', 'someone-else', null));
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'pending' });

    socket.receive(viewerEvent('viewer:rejected', SELF, null));

    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'request-expired' });
  });

  it('ends as rejected when the presenter rejects the request', () => {
    const { session, socket } = joined({}, 'pending');
    socket.receive(viewerEvent('viewer:rejected', SELF, 'reject-1'));
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'rejected' });
  });

  it('explains missing media support instead of hanging during admission', () => {
    vi.stubGlobal('MediaStream', undefined);
    const session = new ViewerSession('room', 'secret');
    session.requestAccess(null);
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'failed', failure: 'unsupported' });
    expect(FakeWebSocket.instances).toHaveLength(0);
  });

  it('says a stale link failed, not that the room is friends-only', () => {
    const { session, socket } = joining();
    socket.receive(refused('authentication_failed'));
    expect(session.getSnapshot().phase)
      .toEqual({ kind: 'ended', reason: 'failed', failure: 'authentication_failed' });
  });

  it('stops waiting as soon as a friends-only room asks a browser without an identity', async () => {
    const { session, socket } = joining();
    socket.receive(identityChallenge());
    await flush();
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'failed', failure: 'friends-only' });
    expect(socket.closed).toBe(true);
  });

  it('answers a friends-only room, and says so when it does not know this identity', async () => {
    identity.snapshot = { status: 'ready', publicKeyBase64: 'key' };
    const { session, socket } = joining();
    socket.receive(identityChallenge());
    await flush();
    expect(socket.sentOfType('auth:identity')).toMatchObject({ publicKey: 'key' });
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'joining', friendsOnly: true });

    socket.receive(refused('authentication_failed'));
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'failed', failure: 'not-on-list' });
  });

  it('ignores an identity check that finishes after the viewer left and came back', async () => {
    const { session, socket } = joining();
    socket.receive(identityChallenge());
    session.disconnect();
    session.requestAccess(null);
    await flush();
    expect(session.getSnapshot().phase).toEqual({ kind: 'joining', retrying: false, friendsOnly: false });
    session.disconnect();
  });

  it('keeps chat that cannot be delivered out of the conversation', async () => {
    const { session, socket } = joined();
    const texts = () => session.chat.getSnapshot().entries.map((entry) => entry.text);
    // Before the first connection a line waits for the presenter's channel.
    expect(session.sendChat('  hello  ')).toBe(true);
    expect(session.chat.getSnapshot().entries[0]).toMatchObject({ sender: 'Guest', text: 'hello', self: true });

    socket.receive(offer('111'));
    await flush();
    FakePeerConnection.latest().setState('connected');
    expect(session.sendChat('x'.repeat(2_001))).toBe(false);
    FakePeerConnection.latest().setState('failed');
    expect(session.sendChat('are you there?')).toBe(false);
    expect(texts()).toEqual(['hello']);

    socket.receive({ type: 'room:closed', protocolVersion: PROTOCOL_VERSION, serverTimestamp: NOW });
    expect(session.sendChat('goodbye')).toBe(false);
    expect(texts()).toEqual(['hello']);
  });

  it('counts who else was watching when it joined', () => {
    const other: PeerSnapshot = {
      peerId: 'viewer-2', displayName: 'Mara', role: 'viewer', viewerState: 'approved',
      connected: true, joinedAt: NOW, friendCode: null,
    };
    const { session } = joined({ approvedViewers: [{ ...other, peerId: SELF, displayName: 'June' }, other] });
    expect(session.getSnapshot()).toMatchObject({ displayName: 'June', room: { othersWatching: 1 } });
    session.disconnect();
  });

  it('expires playback immediately on wake before the timer runs', async () => {
    const { session, socket } = joined({ expiresInSeconds: 2 });
    socket.receive(offer('111'));
    await flush();
    vi.setSystemTime(Date.now() + 3000);
    window.dispatchEvent(new Event('pageshow'));
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'room-expired' });
    expect(socket.closed).toBe(true);
    expect(FakePeerConnection.latest().connectionState).toBe('closed');
  });

  it('ends viewer playback when reconnection stalls', async () => {
    const { session, socket } = joined();
    socket.receive(offer('111'));
    await flush();
    socket.drop();
    vi.advanceTimersByTime(60_000);
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'failed', failure: 'lost' });
    expect(FakeWebSocket.latest().closed).toBe(true);
    expect(FakePeerConnection.latest().connectionState).toBe('closed');
  });

  it('ends when an error reports the room closed', () => {
    const { session, socket } = joined();
    socket.receive(error('anything', 'room_closed'));
    expect(session.getSnapshot().phase).toEqual({ kind: 'ended', reason: 'room-ended' });
  });

  it('settles a name save interrupted by a dropped socket when it re-authenticates', async () => {
    const { session, socket } = joined();
    session.openNameEditor();
    session.changeNameDraft('Ada');
    session.saveDisplayName();
    expect(session.getSnapshot().nameEditor).toMatchObject({ kind: 'saving' });
    expect(socket.sentOfType('viewer:update-display-name')).toMatchObject({ displayName: 'Ada' });

    socket.drop();
    await vi.advanceTimersByTimeAsync(1_000);
    const resumed = FakeWebSocket.latest();
    resumed.open();
    resumed.receive(authSucceeded({}, 'approved', null));

    expect(session.getSnapshot().nameEditor).toEqual({
      kind: 'editing',
      draft: 'Ada',
      error: NAME_NOT_SAVED,
    });
    session.disconnect();
  });

  it('shows a failed save on the editor and starts clean when reopened', () => {
    const { session, socket } = joined();
    session.openNameEditor();
    session.changeNameDraft('Ada');
    session.saveDisplayName();
    const request = socket.sentOfType('viewer:update-display-name');

    socket.receive(error(request.requestId as string, 'invalid_message'));
    expect(session.getSnapshot().nameEditor).toEqual({ kind: 'editing', draft: 'Ada', error: NAME_NOT_SAVED });
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'admitted' });

    session.cancelNameEdit();
    session.openNameEditor();
    expect(session.getSnapshot().nameEditor).toEqual({ kind: 'editing', draft: '' });
    session.disconnect();
  });

  it('can join again after a teardown, as a StrictMode remount does', () => {
    const session = new ViewerSession('room', 'secret');
    session.requestAccess(null);
    session.disconnect();
    expect(session.getSnapshot().phase).toEqual({ kind: 'idle' });

    session.requestAccess(null);

    expect(FakeWebSocket.instances).toHaveLength(2);
    expect(session.getSnapshot().phase).toEqual({ kind: 'joining', retrying: false, friendsOnly: false });
    session.disconnect();
  });

  it('shows the retry loop before the first authentication', async () => {
    const session = new ViewerSession('room', 'secret');
    session.requestAccess(null);
    FakeWebSocket.latest().drop();

    expect(session.getSnapshot().phase).toMatchObject({ kind: 'joining', retrying: true });
    await vi.advanceTimersByTimeAsync(1_000);
    FakeWebSocket.latest().open();
    expect(session.getSnapshot().phase).toMatchObject({ kind: 'joining', retrying: false });
    session.disconnect();
  });
});

function joining(): { session: ViewerSession; socket: FakeWebSocket } {
  const session = new ViewerSession('room', 'secret');
  session.requestAccess(null);
  const socket = FakeWebSocket.latest();
  socket.open();
  return { session, socket };
}

function joined(
  snapshot: Partial<RoomSnapshot> = {},
  viewerState: ViewerState = 'approved',
): { session: ViewerSession; socket: FakeWebSocket } {
  const { session, socket } = joining();
  socket.receive(authSucceeded(snapshot, viewerState));
  return { session, socket };
}

function authSucceeded(
  snapshot: Partial<RoomSnapshot> = {},
  viewerState: ViewerState = 'approved',
  displayName: string | null = null,
): ServerMessage {
  const self: PeerSnapshot = {
    peerId: SELF,
    displayName,
    role: 'viewer',
    viewerState,
    connected: true,
    joinedAt: NOW,
    friendCode: null,
  };
  return {
    type: 'auth:succeeded',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'auth',
    serverTimestamp: NOW,
    roomId: 'room',
    peerId: SELF,
    role: 'viewer',
    resumeToken: 'resume-token',
    resumeExpiresAt: NOW,
    snapshot: {
      roomId: 'room',
      lifecycle: 'open',
      sharingState: 'live',
      accessPolicy: viewerState === 'pending' ? 'approvalRequired' : 'public',
      maximumViewers: 10,
      expiresAt: NOW,
      expiresInSeconds: 3_600,
      presenterConnected: true,
      pendingViewers: viewerState === 'pending' ? [self] : [],
      approvedViewers: viewerState === 'approved' ? [self] : [],
      ...snapshot,
    },
    iceConfiguration: { expiresAt: '2099-01-01T00:00:00Z', iceServers: [] },
  };
}

function identityChallenge(): ServerMessage {
  return {
    type: 'auth:identity-challenge',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'auth',
    serverTimestamp: NOW,
    nonce: 'nonce',
  };
}

function refused(code: 'authentication_failed'): ServerMessage {
  return {
    type: 'auth:failed',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'auth',
    serverTimestamp: NOW,
    code,
    message: 'Authentication failed.',
  };
}

function offer(sessionId: string, version = 2): ServerMessage {
  return {
    type: 'signal:offer',
    protocolVersion: PROTOCOL_VERSION,
    requestId: `offer-${sessionId}-${version}`,
    serverTimestamp: NOW,
    sourcePeerId: PRESENTER,
    sdp: `v=0\r\no=- ${sessionId} ${version} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n`,
    iceRestart: false,
  };
}

function sharingUpdated(sharingState: 'idle' | 'live' | 'paused'): ServerMessage {
  return {
    type: 'room:sharing-state-updated',
    protocolVersion: PROTOCOL_VERSION,
    requestId: 'sharing',
    serverTimestamp: NOW,
    sharingState,
  };
}

function viewerEvent(
  type: 'viewer:kicked' | 'viewer:rejected',
  peerId: string,
  requestId: string | null,
): ServerMessage {
  return { type, protocolVersion: PROTOCOL_VERSION, requestId, serverTimestamp: NOW, peerId };
}

function error(requestId: string, code: 'invalid_destination' | 'invalid_message' | 'room_closed'): ServerMessage {
  return {
    type: 'error',
    protocolVersion: PROTOCOL_VERSION,
    requestId,
    serverTimestamp: NOW,
    code,
    message: 'Rejected.',
  };
}

async function flush(): Promise<void> {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
}

class FakeWebSocket extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static readonly instances: FakeWebSocket[] = [];

  public readyState: number = FakeWebSocket.CONNECTING;
  public closed = false;
  public readonly sent: Array<Record<string, unknown>> = [];

  public constructor(public readonly url: string) {
    super();
    FakeWebSocket.instances.push(this);
  }

  public static latest(): FakeWebSocket {
    const socket = FakeWebSocket.instances.at(-1);
    if (!socket) throw new Error('No socket was opened.');
    return socket;
  }

  public open(): void {
    this.readyState = FakeWebSocket.OPEN;
    this.dispatchEvent(new Event('open'));
  }

  public receive(message: ServerMessage): void {
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }));
  }

  public send(raw: string): void {
    this.sent.push(JSON.parse(raw) as Record<string, unknown>);
  }

  public sentOfType(type: string): Record<string, unknown> {
    const message = [...this.sent].reverse().find((candidate) => candidate.type === type);
    if (!message) throw new Error(`Nothing of type ${type} was sent.`);
    return message;
  }

  public close(): void {
    this.closed = true;
    this.readyState = FakeWebSocket.CLOSING;
  }

  public drop(): void {
    this.readyState = FakeWebSocket.CLOSED;
    this.dispatchEvent(new CloseEvent('close'));
  }
}

class FakeMediaStream {
  public getTracks(): MediaStreamTrack[] {
    return [];
  }
}

class FakePeerConnection {
  static readonly instances: FakePeerConnection[] = [];

  connectionState: RTCPeerConnectionState = 'new';
  iceConnectionState: RTCIceConnectionState = 'new';
  signalingState: RTCSignalingState = 'stable';
  remoteDescription: RTCSessionDescriptionInit | null = null;
  onicecandidate: ((event: { candidate: unknown }) => void) | null = null;
  ontrack: ((event: RTCTrackEvent) => void) | null = null;
  ondatachannel: ((event: RTCDataChannelEvent) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  oniceconnectionstatechange: (() => void) | null = null;
  onsignalingstatechange: (() => void) | null = null;

  public constructor() {
    FakePeerConnection.instances.push(this);
  }

  public static latest(): FakePeerConnection {
    const connection = FakePeerConnection.instances.at(-1);
    if (!connection) throw new Error('No peer connection was created.');
    return connection;
  }

  public setState(state: RTCPeerConnectionState): void {
    this.connectionState = state;
    this.onconnectionstatechange?.();
  }

  /** Chrome does this to every connection when the computer goes to sleep. */
  public closeByBrowser(): void {
    this.close();
    this.onsignalingstatechange?.();
  }

  public emitCandidate(): void {
    this.onicecandidate?.({
      candidate: { toJSON: () => ({ candidate: 'candidate:1', sdpMid: '0', sdpMLineIndex: 0 }) },
    });
  }

  public setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void> {
    this.remoteDescription = description;
    return Promise.resolve();
  }

  public addIceCandidate(): Promise<void> {
    return Promise.resolve();
  }

  public createAnswer(): Promise<RTCSessionDescriptionInit> {
    return Promise.resolve({ type: 'answer', sdp: 'v=0' });
  }

  public setLocalDescription(): Promise<void> {
    return Promise.resolve();
  }

  public getStats(): Promise<RTCStatsReport> {
    return Promise.resolve(new Map() as unknown as RTCStatsReport);
  }

  public close(): void {
    this.connectionState = 'closed';
    this.signalingState = 'closed';
  }
}
