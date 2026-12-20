import type { IceConfiguration } from '@/generated/protocol';

import { sdpSessionId, ViewerPeerConnection } from './viewer-peer-connection';

const iceConfiguration: IceConfiguration = {
  expiresAt: '2099-01-01T00:00:00Z',
  iceServers: [],
};

describe('viewer peer connection track adoption', () => {
  beforeEach(() => {
    FakePeerConnection.instances.length = 0;
    vi.stubGlobal('MediaStream', FakeMediaStream);
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('retries a rejected credential refresh on the same peer before answering a restart', async () => {
    const { viewer, connection } = await connectedViewer();
    connection.setConfiguration.mockImplementationOnce(() => { throw new Error('rejected'); });
    const iceServers = [{ urls: ['turn:relay.test'], username: 'new', credential: 'fresh' }];
    viewer.configure({ ...iceConfiguration, iceServers });
    await viewer.acceptOffer('presenter', 'offer', true);
    expect(connection.setConfiguration).toHaveBeenCalledTimes(2);
    expect(connection.setConfiguration).toHaveBeenLastCalledWith({ iceServers, bundlePolicy: 'max-bundle' });
    expect(FakePeerConnection.instances).toHaveLength(1);
    viewer.close();
  });

  it('bounds candidates waiting for an offer', async () => {
    const { viewer } = viewerWithSignals();
    const added = vi.spyOn(FakePeerConnection.prototype, 'addIceCandidate');
    for (let i = 0; i < 150; i++) await viewer.addRemoteCandidate({ candidate: String(i) });
    await viewer.acceptOffer('presenter', 'offer');
    expect(added).toHaveBeenCalledTimes(128);
    added.mockRestore();
    viewer.close();
  });

  it('merges tracks delivered in separate remote streams into one stream', async () => {
    const { viewer, onStream, connection } = await connectedViewer();
    const audio = fakeTrack('audio-1', 'audio');
    const video = fakeTrack('video-1', 'video');

    connection.fireTrack(audio, [new FakeMediaStream()]);
    connection.fireTrack(video, [new FakeMediaStream()]);

    expect(onStream).toHaveBeenCalledTimes(2);
    const stream = onStream.mock.calls[1]?.[0] as unknown as FakeMediaStream;
    expect(onStream.mock.calls[0]?.[0]).toBe(stream);
    expect(trackIds(stream)).toEqual(['audio-1', 'video-1']);
    viewer.close();
  });

  it('ignores a re-fired ontrack for a track it already holds', async () => {
    const { viewer, onStream, connection } = await connectedViewer();
    const video = fakeTrack('video-1', 'video');

    connection.fireTrack(video, []);
    connection.fireTrack(video, [new FakeMediaStream()]);

    expect(onStream).toHaveBeenCalledTimes(1);
    const stream = onStream.mock.calls[0]?.[0] as FakeMediaStream;
    expect(trackIds(stream)).toEqual(['video-1']);
    viewer.close();
  });

  it('replaces a same-kind track when a renegotiation swaps the sender', async () => {
    const { viewer, onStream, connection } = await connectedViewer();
    connection.fireTrack(fakeTrack('audio-1', 'audio'), []);
    connection.fireTrack(fakeTrack('video-1', 'video'), []);

    connection.fireTrack(fakeTrack('video-2', 'video'), []);

    const stream = onStream.mock.lastCall?.[0] as unknown as FakeMediaStream;
    expect(trackIds(stream)).toEqual(['audio-1', 'video-2']);
    viewer.close();
  });

  it('drops an ended track and reports the mutation', async () => {
    const { viewer, onStream, connection } = await connectedViewer();
    const audio = fakeTrack('audio-1', 'audio');
    const video = fakeTrack('video-1', 'video');
    connection.fireTrack(audio, []);
    connection.fireTrack(video, []);

    audio.end();

    expect(onStream).toHaveBeenCalledTimes(3);
    const stream = onStream.mock.lastCall?.[0] as unknown as FakeMediaStream;
    expect(trackIds(stream)).toEqual(['video-1']);
    viewer.close();
  });

  it('stays quiet when a track ends after close', async () => {
    const { viewer, onStream, connection } = await connectedViewer();
    const video = fakeTrack('video-1', 'video');
    connection.fireTrack(video, []);
    viewer.close();
    const callsAtClose = onStream.mock.calls.length;

    video.end();

    expect(onStream).toHaveBeenCalledTimes(callsAtClose);
  });
});

describe('viewer peer connection offers', () => {
  beforeEach(() => {
    FakePeerConnection.instances.length = 0;
    vi.stubGlobal('MediaStream', FakeMediaStream);
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('requests a resume offer only for a missing or terminal transport', async () => {
    const { viewer } = viewerWithSignals();
    expect(viewer.needsOffer).toBe(true);
    await viewer.acceptOffer('presenter-1', offerSdp('111', 2));
    const connection = FakePeerConnection.instances[0]!;
    for (const state of ['new', 'connecting', 'connected', 'disconnected'] as const) {
      connection.connectionState = state;
      expect(viewer.needsOffer).toBe(false);
    }
    connection.connectionState = 'failed';
    expect(viewer.needsOffer).toBe(true);
    viewer.close();
    expect(viewer.needsOffer).toBe(true);
  });

  it('reads the session id from the SDP origin line', () => {
    expect(sdpSessionId(offerSdp('4611731400430051336', 2))).toBe('4611731400430051336');
    expect(sdpSessionId('v=0\r\ns=-\r\n')).toBeNull();
  });

  it('renegotiates a plain offer from the same SDP session on the existing connection', async () => {
    const { viewer, sendSignal } = viewerWithSignals();
    await viewer.acceptOffer('presenter-1', offerSdp('111', 2));
    await viewer.acceptOffer('presenter-1', offerSdp('111', 3));

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(FakePeerConnection.instances[0]!.remoteDescription?.sdp).toBe(offerSdp('111', 3));
    expect(answers(sendSignal)).toBe(2);
    viewer.close();
  });

  it('renegotiates an ICE restart offer on the existing connection', async () => {
    const { viewer } = viewerWithSignals();
    await viewer.acceptOffer('presenter-1', offerSdp('111', 2));
    await viewer.acceptOffer('presenter-1', offerSdp('111', 3), true);

    expect(FakePeerConnection.instances).toHaveLength(1);
    viewer.close();
  });

  it('answers an offer from a rebuilt presenter connection on a fresh connection', async () => {
    const { viewer, sendSignal, onState } = viewerWithSignals();
    await viewer.acceptOffer('presenter-1', offerSdp('111', 2));
    const stale = FakePeerConnection.instances[0]!;

    await viewer.acceptOffer('presenter-1', offerSdp('222', 2));

    expect(FakePeerConnection.instances).toHaveLength(2);
    expect(stale.connectionState).toBe('closed');
    const fresh = FakePeerConnection.instances[1]!;
    expect(fresh.remoteDescription?.sdp).toBe(offerSdp('222', 2));
    expect(answers(sendSignal)).toBe(2);
    // The replaced connection's late events no longer reach the session.
    expect(stale.onconnectionstatechange).toBeNull();
    fresh.connectionState = 'connected';
    fresh.onconnectionstatechange?.();
    expect(onState).toHaveBeenLastCalledWith('connected', 'new');
    viewer.close();
  });
});

function viewerWithSignals(): {
  viewer: ViewerPeerConnection;
  sendSignal: ReturnType<typeof vi.fn>;
  onState: ReturnType<typeof vi.fn>;
} {
  const sendSignal = vi.fn();
  const onState = vi.fn();
  const viewer = new ViewerPeerConnection({
    sendSignal,
    onStream: vi.fn(),
    onMetrics: vi.fn(),
    onState,
    onChat: vi.fn(),
  });
  viewer.configure(iceConfiguration);
  return { viewer, sendSignal, onState };
}

function answers(sendSignal: ReturnType<typeof vi.fn>): number {
  return sendSignal.mock.calls.filter(
    ([message]) => (message as { type: string }).type === 'signal:answer',
  ).length;
}

function offerSdp(sessionId: string, version: number): string {
  return `v=0\r\no=- ${sessionId} ${version} IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n`;
}

async function connectedViewer(): Promise<{
  viewer: ViewerPeerConnection;
  onStream: ReturnType<typeof vi.fn>;
  connection: FakePeerConnection;
}> {
  const onStream = vi.fn();
  const viewer = new ViewerPeerConnection({
    sendSignal: vi.fn(),
    onStream,
    onMetrics: vi.fn(),
    onState: vi.fn(),
    onChat: vi.fn(),
  });
  viewer.configure(iceConfiguration);
  await viewer.acceptOffer('presenter-1', 'v=0');
  const connection = FakePeerConnection.instances[0];
  if (!connection) throw new Error('Expected an active peer connection.');
  return { viewer, onStream, connection };
}

function trackIds(stream: FakeMediaStream): string[] {
  return stream.getTracks().map((track) => track.id);
}

function fakeTrack(id: string, kind: 'audio' | 'video'): FakeTrack {
  return new FakeTrack(id, kind);
}

class FakeTrack {
  readonly #endedListeners: Array<() => void> = [];

  public constructor(
    public readonly id: string,
    public readonly kind: 'audio' | 'video',
  ) {}

  public addEventListener(type: string, listener: () => void): void {
    if (type === 'ended') this.#endedListeners.push(listener);
  }

  public end(): void {
    for (const listener of this.#endedListeners) listener();
  }
}

class FakeMediaStream {
  readonly #tracks: FakeTrack[] = [];

  public getTracks(): FakeTrack[] {
    return [...this.#tracks];
  }

  public addTrack(track: FakeTrack): void {
    if (!this.#tracks.includes(track)) this.#tracks.push(track);
  }

  public removeTrack(track: FakeTrack): void {
    const index = this.#tracks.indexOf(track);
    if (index >= 0) this.#tracks.splice(index, 1);
  }
}

class FakePeerConnection {
  readonly getConfiguration = () => ({ bundlePolicy: 'max-bundle' });
  readonly setConfiguration = vi.fn();
  static readonly instances: FakePeerConnection[] = [];

  connectionState: RTCPeerConnectionState = 'new';
  iceConnectionState: RTCIceConnectionState = 'new';
  remoteDescription: RTCSessionDescription | null = null;
  onicecandidate: ((event: RTCPeerConnectionIceEvent) => void) | null = null;
  ontrack: ((event: RTCTrackEvent) => void) | null = null;
  ondatachannel: ((event: RTCDataChannelEvent) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  oniceconnectionstatechange: (() => void) | null = null;

  public constructor() {
    FakePeerConnection.instances.push(this);
  }

  public fireTrack(track: FakeTrack, streams: FakeMediaStream[]): void {
    this.ontrack?.({ track, streams } as unknown as RTCTrackEvent);
  }

  public setRemoteDescription(description: RTCSessionDescriptionInit): Promise<void> {
    this.remoteDescription = description as RTCSessionDescription;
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
  }
}
