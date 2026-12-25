import { reconnectDelay, SignalingClient, type SignalingState } from './signaling-client';

describe('signaling reconnect backoff', () => {
  it('uses bounded exponential delays with jitter', () => {
    expect(reconnectDelay(0, 0)).toBe(375);
    expect(reconnectDelay(1, 0.5)).toBe(1000);
    expect(reconnectDelay(20, 1)).toBe(12_500);
  });

  it('ignores a stale socket close after a replacement connection starts', () => {
    vi.useFakeTimers();
    const sockets: FakeWebSocket[] = [];
    const client = new SignalingClient({
      url: 'ws://example.test/api/v1/ws',
      roomId: 'room',
      role: 'presenter',
      authentication: {
        type: 'auth:presenter',
        protocolVersion: 2,
        requestId: 'auth',
        roomId: 'room',
        presenterSecret: 'secret',
      },
      onMessage: vi.fn(),
      onDeadline: vi.fn(),
      onStateChange: vi.fn(),
      storage: memoryStorage(),
      webSocketFactory: () => {
        const socket = new FakeWebSocket();
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
    });

    client.connect();
    const stale = sockets[0]!;
    client.disconnect(false);
    client.connect();
    sockets[1]!.open();
    stale.finishClose();
    vi.advanceTimersByTime(20_000);

    expect(sockets).toHaveLength(2);
    vi.useRealTimers();
  });
});

const TIMESTAMP = '2099-01-01T00:00:00Z';
const AUTHENTICATED = JSON.stringify({
  type: 'auth:succeeded', protocolVersion: 5, requestId: 'auth', serverTimestamp: TIMESTAMP,
  roomId: 'room', peerId: 'host', role: 'presenter', resumeToken: 'token', resumeExpiresAt: TIMESTAMP,
  snapshot: {
    roomId: 'room', lifecycle: 'open', sharingState: 'idle', accessPolicy: 'public',
    maximumViewers: 4, expiresAt: TIMESTAMP, expiresInSeconds: 3600, presenterConnected: true,
    pendingViewers: [], approvedViewers: [],
  },
  iceConfiguration: { expiresAt: TIMESTAMP, iceServers: [] },
});

describe('signaling failure states', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('resumes a silent authenticated socket without waiting for its close event', () => {
    vi.useFakeTimers();
    const { client, sockets } = presenterClient();
    client.connect();
    const socket = sockets[0]!;
    socket.open();
    socket.receive(AUTHENTICATED);
    expect(client.state).toBe('connected');
    vi.advanceTimersByTime(30_000);
    expect(socket.sent[1]).toContain('ice:refresh');
    vi.advanceTimersByTime(10_000);
    expect(socket.closeCode).toBe(4003);
    expect(client.state).toBe('reconnecting');
    vi.advanceTimersByTime(1000);
    sockets[1]!.open();
    socket.finishClose();
    expect(sockets[1]!.sent[0]).toContain('session:resume');
    expect(client.state).toBe('authenticating');
    client.disconnect(false);
  });

  it('replaces a working socket at once to resume, and only a working one', () => {
    vi.useFakeTimers();
    const { client, sockets } = presenterClient();
    client.connect();
    client.resumeNow();
    sockets[0]!.open();
    client.resumeNow();
    expect(sockets).toHaveLength(1);

    sockets[0]!.receive(AUTHENTICATED);
    client.resumeNow();
    expect(sockets).toHaveLength(2);
    expect(sockets[0]!.closeCode).toBe(1000);
    expect(client.state).toBe('reconnecting');

    // The old socket's end says nothing about the new one.
    sockets[0]!.finishClose();
    sockets[1]!.open();
    expect(sockets[1]!.sent[0]).toContain('session:resume');
    vi.advanceTimersByTime(20_000);
    expect(sockets).toHaveLength(2);
    client.disconnect(false);
  });

  it('reconnects instead of failing on a frame it cannot parse', () => {
    vi.useFakeTimers();
    const { client, sockets, states } = presenterClient();
    client.connect();
    sockets[0]!.open();

    sockets[0]!.receive('{"type":"not-a-message"}');

    expect(states).not.toContain('failed');
    expect(client.state).toBe('reconnecting');
    expect(sockets[0]!.closeCode).toBe(4002);
    vi.advanceTimersByTime(20_000);
    expect(sockets).toHaveLength(2);
  });

  it('fails terminally when the original authentication is rejected', () => {
    vi.useFakeTimers();
    const { client, sockets, states } = presenterClient();
    client.connect();
    sockets[0]!.open();

    sockets[0]!.receive(JSON.stringify({
      type: 'auth:failed',
      protocolVersion: 5,
      requestId: 'auth',
      serverTimestamp: '2026-01-01T00:00:00Z',
      code: 'authentication_failed',
      message: 'Authentication failed.',
    }));
    sockets[0]!.finishClose();
    vi.advanceTimersByTime(20_000);

    expect(states.at(-1)).toBe('failed');
    expect(sockets).toHaveLength(1);
  });
});

function presenterClient(): {
  client: SignalingClient;
  sockets: FakeWebSocket[];
  states: SignalingState[];
} {
  const sockets: FakeWebSocket[] = [];
  const states: SignalingState[] = [];
  const client = new SignalingClient({
    url: 'ws://example.test/api/v1/ws',
    roomId: 'room',
    role: 'presenter',
    authentication: {
      type: 'auth:presenter',
      protocolVersion: 5,
      requestId: 'auth',
      roomId: 'room',
      presenterSecret: 'secret',
    },
    onMessage: vi.fn(),
    onDeadline: vi.fn(),
    onStateChange: (state) => states.push(state),
    storage: memoryStorage(),
    webSocketFactory: () => {
      const socket = new FakeWebSocket();
      sockets.push(socket);
      return socket as unknown as WebSocket;
    },
  });
  return { client, sockets, states };
}

class FakeWebSocket extends EventTarget {
  public readyState: number = WebSocket.CONNECTING;
  public readonly sent: string[] = [];
  public closeCode: number | undefined;

  public open(): void {
    this.readyState = WebSocket.OPEN;
    this.dispatchEvent(new Event('open'));
  }

  public receive(data: string): void {
    this.dispatchEvent(new MessageEvent('message', { data }));
  }

  public send(value: string): void {
    this.sent.push(value);
  }

  public close(code?: number): void {
    this.closeCode = code;
    this.readyState = WebSocket.CLOSING;
  }

  public finishClose(): void {
    this.readyState = WebSocket.CLOSED;
    this.dispatchEvent(new CloseEvent('close'));
  }
}

function memoryStorage(): Pick<Storage, 'getItem' | 'setItem' | 'removeItem'> {
  const values = new Map<string, string>();
  return {
    getItem: (key) => values.get(key) ?? null,
    setItem: (key, value) => values.set(key, value),
    removeItem: (key) => values.delete(key),
  };
}
