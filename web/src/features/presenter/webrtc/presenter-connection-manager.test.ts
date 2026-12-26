import type { ClientMessage, IceConfiguration } from '@/generated/protocol';
import { CHAT_MAX_QUEUED_MESSAGES } from '@/lib/chat/chat-channel';
import { DiagnosticsCollector } from '@/lib/diagnostics/diagnostics-collector';

import { PresenterConnectionManager } from './presenter-connection-manager';

const iceConfiguration: IceConfiguration = {
  expiresAt: '2099-01-01T00:00:00Z',
  iceServers: [],
};

describe('presenter connection manager reconfiguration', () => {
  beforeEach(() => {
    FakePeerConnection.instances.length = 0;
    FakePeerConnection.failDataChannel = false;
    FakeSender.setParametersGate = null;
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('rotates TURN credentials independently without restarting healthy peers', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('one');
    const first = activeConnection();
    await manager.addApprovedViewer('two');
    const second = FakePeerConnection.instances[1]!;
    first.setConfiguration.mockImplementationOnce(() => { throw new Error('closing'); });
    const iceServers = [{ urls: ['turn:relay.test'], username: 'new', credential: 'fresh' }];
    await manager.configure({ ...iceConfiguration, iceServers }, 'text', 'adaptive', 'auto');
    expect(second.setConfiguration).toHaveBeenCalledWith({ iceServers, iceTransportPolicy: 'relay' });
    expect(second.restartIce).not.toHaveBeenCalled();
    expect(FakePeerConnection.instances).toHaveLength(2);
    manager.stopAll();
  });

  it.each(['original', 'rotated'])('signals the actual ICE generation on a %s source offer', async (generation) => {
    const sendSignal = vi.fn();
    const manager = new PresenterConnectionManager({
      sendSignal, onStatus: vi.fn(), onChat: vi.fn(), diagnostics: new DiagnosticsCollector(),
    });
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    const connection = activeConnection();
    connection.currentLocalDescription = { type: 'offer', sdp: 'v=0\r\na=ice-ufrag:original\r\n' };
    connection.signalingState = 'stable';
    vi.spyOn(connection, 'createOffer').mockResolvedValue({
      type: 'offer', sdp: `v=0\r\na=ice-ufrag:${generation}\r\n`,
    });
    sendSignal.mockClear();
    await manager.replaceSource(streamWith(videoTrack('source')));
    expect(sendSignal).toHaveBeenCalledWith(expect.objectContaining({
      type: 'signal:offer', iceRestart: generation === 'rotated',
    }));
    manager.stopAll();
  });

  it('reapplies a motion profile when an active text source is replaced', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.setSource(streamWith(videoTrack('text')));
    await manager.addApprovedViewer('viewer-1');
    const connection = activeConnection();

    expect(connection.videoSender.parameters().encodings[0]?.maxFramerate).toBe(30);

    await manager.configure(iceConfiguration, 'motion', 'adaptive', 'auto');
    expect(connection.videoSender.parameters().encodings[0]?.maxFramerate).toBe(30);

    await expect(manager.replaceSource(streamWith(videoTrack('motion')))).resolves.toEqual([]);

    expect(connection.videoSender.parameters().encodings[0]).toMatchObject({
      maxBitrate: 24_000_000,
      maxFramerate: 60,
      scaleResolutionDownBy: 1,
    });
    expect(manager.statuses[0]?.profile.id).toBe('motion-high');
    manager.stopAll();
  });

  it('ignores queued ICE events from a replaced viewer connection', async () => {
    const onStatus = vi.fn();
    const sendSignal = vi.fn();
    const manager = new PresenterConnectionManager({
      sendSignal,
      onStatus,
      onChat: vi.fn(),
      diagnostics: new DiagnosticsCollector(),
    });
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    const old = activeConnection();
    const notify = old.oniceconnectionstatechange;
    const candidate = old.onicecandidate;
    await manager.replaceViewerConnection('viewer-1');
    expect(old.oniceconnectionstatechange).toBeNull();
    onStatus.mockClear();
    sendSignal.mockClear();
    notify?.();
    candidate?.({ candidate: { toJSON: () => ({ candidate: 'obsolete' }) } } as RTCPeerConnectionIceEvent);
    expect(onStatus).not.toHaveBeenCalled();
    expect(sendSignal).not.toHaveBeenCalled();
    manager.stopAll();
  });

  it('replaces only the approved viewer that lost its transport', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');
    const [first, second] = FakePeerConnection.instances;
    await manager.replaceViewerConnection('unknown');
    await manager.replaceViewerConnection('viewer-1');
    expect(FakePeerConnection.instances).toHaveLength(3);
    expect(first!.connectionState).toBe('closed');
    expect(second!.connectionState).not.toBe('closed');
    manager.stopAll();
  });

  it('rolls every sender back when one viewer rejects a source replacement', async () => {
    const manager = createManager();
    const previousTrack = videoTrack('previous');
    const replacementTrack = videoTrack('replacement');
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.setSource(streamWith(previousTrack));
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');
    const [first, second] = FakePeerConnection.instances;
    second!.videoSender.replaceTrack.mockRejectedValueOnce(new Error('replacement failed'));

    await expect(manager.setSource(streamWith(replacementTrack))).resolves.toEqual(['viewer-2']);

    expect(first!.videoSender.track).toBe(previousTrack);
    expect(second!.videoSender.track).toBe(previousTrack);
    expect(first!.videoSender.replaceTrack).toHaveBeenCalledWith(replacementTrack);
    expect(first!.videoSender.replaceTrack).toHaveBeenLastCalledWith(previousTrack);

    // The manager also retains the previous source for peers created after the
    // failed operation, rather than committing a split-brain source state.
    await manager.addApprovedViewer('viewer-3');
    expect(FakePeerConnection.instances[2]!.videoSender.track).toBe(previousTrack);
    manager.stopAll();
  });

  it('renegotiates when rollback removes a newly-added audio sender', async () => {
    const sendSignal = vi.fn<(message: ClientMessage) => void>();
    const manager = new PresenterConnectionManager({
      sendSignal,
      onStatus: vi.fn(),
      onChat: vi.fn(),
      diagnostics: new DiagnosticsCollector(),
    });
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.setSource(streamWith(videoTrack('previous')));
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');
    const [first, second] = FakePeerConnection.instances;
    second!.videoSender.replaceTrack.mockRejectedValueOnce(new Error('replacement failed'));
    const offersBefore = sendSignal.mock.calls.filter(
      ([message]) => message.type === 'signal:offer',
    ).length;

    await expect(
      manager.replaceSource(streamWith(videoTrack('replacement'), audioTrack('replacement'))),
    ).resolves.toEqual(['viewer-2']);

    const offersAfter = sendSignal.mock.calls.filter(
      ([message]) => message.type === 'signal:offer',
    ).length;
    expect(offersAfter).toBe(offersBefore + 2);
    expect(first!.audioSenders[0]?.track).toBeNull();
    manager.stopAll();
  });

  it('reapplies the high profile when fixed quality is selected for an active sender', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'motion', 'adaptive', 'auto');
    await manager.setSource(streamWith(videoTrack('motion')));
    await manager.addApprovedViewer('viewer-1');
    const connection = activeConnection();
    const callsBeforeChange = connection.videoSender.setParameters.mock.calls.length;

    await manager.configure(iceConfiguration, 'motion', 'fixed', 'auto');

    expect(connection.videoSender.setParameters.mock.calls.length).toBeGreaterThan(callsBeforeChange);
    expect(connection.videoSender.parameters().encodings[0]).toMatchObject({
      maxBitrate: 24_000_000,
      maxFramerate: 60,
      scaleResolutionDownBy: 1,
    });
    expect(manager.statuses[0]?.profile.id).toBe('motion-high');
    manager.stopAll();
  });

  it('calls a connection weak from the third limited measurement on, until the quality no longer depends on it', async () => {
    vi.useFakeTimers();
    try {
      const manager = createManager();
      await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
      await manager.setSource(streamWith(videoTrack('text')));
      await manager.addApprovedViewer('viewer-1');
      await manager.addApprovedViewer('viewer-2');
      const second = FakePeerConnection.instances[1]!;
      vi.spyOn(activeConnection(), 'getStats').mockResolvedValue(new Map([
        ['video', { id: 'video', type: 'outbound-rtp', kind: 'video', qualityLimitationReason: 'bandwidth' }],
      ]));
      const weak = () => manager.statuses.map((status) => status.weak);
      const measure = () => vi.advanceTimersByTimeAsync(2_000);

      await measure();
      await measure();
      expect(weak()).toEqual([false, false]);
      await measure();
      expect(weak()).toEqual([true, false]);
      expect(manager.statuses[0]?.profile.id).toBe('text-medium');

      // The other viewer refuses the next picture, so everybody keeps this one.
      await manager.configure(iceConfiguration, 'motion', 'adaptive', 'auto');
      second.videoSender.replaceTrack.mockRejectedValueOnce(new Error('replacement failed'));
      await expect(manager.setSource(streamWith(videoTrack('motion')))).resolves.toEqual(['viewer-2']);
      expect(manager.statuses[0]?.profile.id).toBe('text-medium');
      expect(weak()).toEqual([true, false]);

      await manager.configure(iceConfiguration, 'motion', 'fixed', 'auto');
      expect(weak()).toEqual([false, false]);
      manager.stopAll();
    } finally {
      vi.useRealTimers();
    }
  });

  it('pauses senders without closing peers and connects late viewers after resume', async () => {
    const manager = createManager();
    const resumedTrack = videoTrack('resumed');
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.setSource(streamWith(videoTrack('initial')));
    await manager.addApprovedViewer('viewer-1');
    const existingConnection = activeConnection();

    await expect(manager.pauseSource()).resolves.toEqual([]);

    expect(existingConnection.videoSender.replaceTrack).toHaveBeenLastCalledWith(null);
    expect(existingConnection.connectionState).not.toBe('closed');
    expect(manager.statuses).toHaveLength(1);

    await manager.addApprovedViewer('viewer-2');
    expect(FakePeerConnection.instances).toHaveLength(2);

    const resumedStream = streamWith(resumedTrack);
    await expect(manager.setSource(resumedStream)).resolves.toEqual([]);

    expect(existingConnection.videoSender.replaceTrack).toHaveBeenLastCalledWith(resumedTrack);
    expect(FakePeerConnection.instances).toHaveLength(2);
    manager.stopAll();
  });

  it('creates chat-ready peers for approved viewers before any source exists', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(activeConnection().chatChannel.label).toBe('chat');

    await manager.setSource(streamWith(videoTrack('first')));
    expect(FakePeerConnection.instances).toHaveLength(1);
    manager.stopAll();
  });

  it('deduplicates concurrent creation requests for the same viewer', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');

    await Promise.all([
      manager.addApprovedViewer('viewer-1'),
      manager.addApprovedViewer('viewer-1'),
    ]);

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(manager.statuses).toHaveLength(1);
    manager.stopAll();
  });

  it('makes duplicate callers wait for the shared negotiation', async () => {
    const gate = deferred();
    FakeSender.setParametersGate = gate.promise;
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');

    const first = manager.addApprovedViewer('viewer-1');
    await vi.waitFor(() => expect(FakePeerConnection.instances).toHaveLength(1));
    let duplicateFinished = false;
    const duplicate = manager.addApprovedViewer('viewer-1').then(() => {
      duplicateFinished = true;
    });
    await Promise.resolve();

    expect(duplicateFinished).toBe(false);
    gate.resolve();
    await Promise.all([first, duplicate]);
    expect(FakePeerConnection.instances).toHaveLength(1);
    manager.stopAll();
  });

  it('recreates a viewer removed and re-added during in-flight creation', async () => {
    const gate = deferred();
    FakeSender.setParametersGate = gate.promise;
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');

    const first = manager.addApprovedViewer('viewer-1');
    await vi.waitFor(() => expect(FakePeerConnection.instances).toHaveLength(1));
    manager.removeViewer('viewer-1');
    const readded = manager.addApprovedViewer('viewer-1');
    gate.resolve();
    await Promise.all([first, readded]);

    expect(FakePeerConnection.instances).toHaveLength(2);
    expect(FakePeerConnection.instances[0]?.connectionState).toBe('closed');
    expect(manager.statuses).toHaveLength(1);
    manager.stopAll();
  });

  it('cancels an in-flight creation when the viewer is removed', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');

    const creating = manager.addApprovedViewer('viewer-1');
    manager.removeViewer('viewer-1');
    await creating;

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(FakePeerConnection.instances[0]!.connectionState).toBe('closed');
    expect(manager.statuses).toEqual([]);
    manager.stopAll();
  });

  it('closes a peer when synchronous channel setup fails', async () => {
    FakePeerConnection.failDataChannel = true;
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');

    await expect(manager.addApprovedViewer('viewer-1')).rejects.toThrow('channel setup failed');

    expect(FakePeerConnection.instances).toHaveLength(1);
    expect(FakePeerConnection.instances[0]?.connectionState).toBe('closed');
  });

  it('re-offers an idle-born peer when the first source arrives, then replaces silently', async () => {
    const sendSignal = vi.fn<(message: ClientMessage) => void>();
    const manager = new PresenterConnectionManager({
      sendSignal,
      onStatus: vi.fn(),
      onChat: vi.fn(),
      diagnostics: new DiagnosticsCollector(),
    });
    const offerCount = () =>
      sendSignal.mock.calls.filter(([message]) => message.type === 'signal:offer').length;
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    const offersBefore = offerCount();

    await expect(manager.setSource(streamWith(videoTrack('first')))).resolves.toEqual([]);
    expect(offerCount()).toBe(offersBefore + 1);

    await expect(manager.replaceSource(streamWith(videoTrack('second')))).resolves.toEqual([]);
    expect(offerCount()).toBe(offersBefore + 1);
    manager.stopAll();
  });

  it('relays viewer chat stamped with the server-known name, never the claimed sender', async () => {
    const onChat = vi.fn();
    const manager = createManager(onChat);
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    manager.setViewerDisplayName('viewer-1', 'June');
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');
    const [first, second] = FakePeerConnection.instances;
    // The sender field is client-asserted; the hub must replace the spoofed
    // "Presenter" with viewer-1's server-known name.
    const payload = JSON.stringify({ sender: 'Presenter', text: 'hello' });
    const stamped = JSON.stringify({ sender: 'June', text: 'hello' });

    first!.chatChannel.receive(payload);

    expect(second!.chatChannel.sent).toEqual([stamped]);
    expect(first!.chatChannel.sent).toEqual([]);
    expect(onChat).toHaveBeenCalledWith('viewer-1', { sender: 'June', text: 'hello' });

    // A viewer with no known name falls back to "Guest".
    second!.chatChannel.receive(JSON.stringify({ sender: 'June', text: 'hey' }));
    expect(onChat).toHaveBeenLastCalledWith('viewer-2', { sender: 'Guest', text: 'hey' });

    first!.chatChannel.receive('not an envelope');
    expect(second!.chatChannel.sent).toEqual([stamped]);
    expect(onChat).toHaveBeenCalledTimes(2);
    manager.stopAll();
  });

  it('gives a viewer whose channel opens later what was written before, in order', async () => {
    const line = (sender: string, text: string) => JSON.stringify({ sender, text });
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    manager.setViewerDisplayName('viewer-1', 'June');
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');
    const [first, second] = FakePeerConnection.instances;
    second!.chatChannel.readyState = 'connecting';

    manager.sendChat({ sender: 'Presenter', text: 'welcome' });
    first!.chatChannel.receive(line('June', 'hello'));
    manager.sendMarker({ kind: 'marker', name: 'June', x: 1, y: 1 });
    expect(second!.chatChannel.sent).toEqual([]);

    second!.chatChannel.open();
    // A marker from before would point at nothing.
    expect(second!.chatChannel.sent).toEqual([line('Presenter', 'welcome'), line('June', 'hello')]);
    manager.sendChat({ sender: 'Presenter', text: 'ready?' });
    expect(second!.chatChannel.sent).toHaveLength(3);
    manager.stopAll();
  });

  it('keeps a bounded number of messages for a channel that never opens', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    const { chatChannel } = activeConnection();
    chatChannel.readyState = 'connecting';
    for (let i = 0; i < CHAT_MAX_QUEUED_MESSAGES + 5; i += 1) manager.sendChat({ sender: 'Presenter', text: String(i) });
    chatChannel.open();
    expect(chatChannel.sent).toHaveLength(CHAT_MAX_QUEUED_MESSAGES);
    manager.stopAll();
  });

  it('broadcasts presenter chat to every open channel', async () => {
    const manager = createManager();
    await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
    await manager.addApprovedViewer('viewer-1');
    await manager.addApprovedViewer('viewer-2');

    manager.sendChat({ sender: 'Presenter', text: 'welcome' });

    for (const connection of FakePeerConnection.instances) {
      expect(connection.chatChannel.sent).toEqual([
        JSON.stringify({ sender: 'Presenter', text: 'welcome' }),
      ]);
    }
    manager.stopAll();
  });
});

describe('presenter connection manager recovery', () => {
  beforeEach(() => {
    FakePeerConnection.instances.length = 0;
    FakePeerConnection.failDataChannel = false;
    FakeSender.setParametersGate = null;
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('folds a viewer and a manual restart into the restart already in flight', async () => {
    const { manager, restartOffers } = await connectedViewer();
    const connection = activeConnection();

    connection.transitionTo('failed');
    await vi.waitFor(() => expect(restartOffers()).toBe(1));
    await manager.restartIce('viewer-1', 'viewer');
    await manager.restartIce('viewer-1', 'manual');

    expect(restartOffers()).toBe(1);
    expect(connection.restartIce).toHaveBeenCalledTimes(1);
    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'restarting', attempt: 1 });
    expect(manager.statuses[0]?.iceRestartCount).toBe(1);
    manager.stopAll();
  });

  it('applies only the answer to the outstanding offer', async () => {
    const { manager } = await connectedViewer();
    const connection = activeConnection();

    await manager.applyAnswer('viewer-1', 'answer-to-initial-offer');
    expect(connection.setRemoteDescription).toHaveBeenCalledTimes(1);

    // A second answer arrives with no offer outstanding: it is not applied.
    await manager.applyAnswer('viewer-1', 'stale-answer');
    expect(connection.setRemoteDescription).toHaveBeenCalledTimes(1);
    manager.stopAll();
  });

  it('ends a restart on a connected link once its answer is applied', async () => {
    const { manager, restartOffers } = await connectedViewer();
    const connection = activeConnection();
    await manager.applyAnswer('viewer-1', 'initial-answer');
    connection.transitionTo('connected');

    await manager.restartIce('viewer-1', 'manual');
    expect(restartOffers()).toBe(1);
    await manager.applyAnswer('viewer-1', 'restart-answer');

    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'healthy' });
    await manager.restartIce('viewer-1', 'manual');
    expect(restartOffers()).toBe(2);
    manager.stopAll();
  });

  it('resumes a restart that signaling was down for once it reconnects', async () => {
    const { manager, restartOffers, setSignalingUp } = await connectedViewer();
    const connection = activeConnection();

    setSignalingUp(false);
    connection.transitionTo('failed');
    await vi.waitFor(() => expect(manager.statuses[0]?.recovery.kind).toBe('stalled'));
    expect(restartOffers()).toBe(0);

    setSignalingUp(true);
    await manager.resumeRecovery();

    expect(restartOffers()).toBe(1);
    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'restarting', attempt: 2 });
    manager.stopAll();
  });

  it('leaves out a candidate found while the server is out of reach', async () => {
    const { manager, setSignalingUp } = await connectedViewer();
    const candidate = { toJSON: () => ({ candidate: 'candidate:1' }) } as RTCIceCandidate;
    setSignalingUp(false);
    expect(() => activeConnection().onicecandidate?.({ candidate } as RTCPeerConnectionIceEvent)).not.toThrow();
    manager.stopAll();
  });

  it('rebuilds a connection still failed after the grace window, keeping its viewer name', async () => {
    vi.useFakeTimers();
    const onChat = vi.fn();
    const { manager } = await connectedViewer(onChat);
    const failed = activeConnection();

    failed.transitionTo('failed');
    await vi.advanceTimersByTimeAsync(8_000);

    expect(FakePeerConnection.instances).toHaveLength(2);
    expect(failed.connectionState).toBe('closed');
    expect(manager.statuses).toHaveLength(1);
    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'rebuilding' });

    const rebuilt = FakePeerConnection.instances[1]!;
    rebuilt.chatChannel.receive(JSON.stringify({ sender: 'Presenter', text: 'back' }));
    expect(onChat).toHaveBeenLastCalledWith('viewer-1', { sender: 'June', text: 'back' });

    rebuilt.transitionTo('connected');
    await vi.waitFor(() => expect(manager.statuses[0]?.recovery).toEqual({ kind: 'healthy' }));
    manager.stopAll();
  });

  it('rebuilds a connection the browser closed, as it does when the computer sleeps', async () => {
    const { manager, restartOffers, offers } = await connectedViewer();
    const slept = activeConnection();
    slept.transitionTo('connected');

    slept.closeByBrowser();
    await vi.waitFor(() => expect(offers()).toBe(2));

    expect(FakePeerConnection.instances).toHaveLength(2);
    expect(restartOffers()).toBe(0);
    expect(manager.statuses).toHaveLength(1);
    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'rebuilding' });
    FakePeerConnection.instances[1]!.transitionTo('connected');
    expect(manager.statuses[0]?.recovery).toEqual({ kind: 'healthy' });
    manager.stopAll();
  });

  it('rebuilds a closed connection when its viewer asks or the server is back', async () => {
    const { manager, offers } = await connectedViewer();

    activeConnection().closeByBrowser({ silently: true });
    await manager.restartIce('viewer-1', 'viewer');
    expect(offers()).toBe(2);

    FakePeerConnection.instances[1]!.closeByBrowser({ silently: true });
    await manager.resumeRecovery();
    expect(offers()).toBe(3);
    expect(FakePeerConnection.instances).toHaveLength(3);
    manager.stopAll();
  });

  it('creates a viewer again whose connection closed while the server was out of reach', async () => {
    const { manager, offers, setSignalingUp } = await connectedViewer();
    setSignalingUp(false);
    activeConnection().closeByBrowser();
    await vi.waitFor(() => expect(manager.statuses).toHaveLength(0));

    setSignalingUp(true);
    await manager.addApprovedViewer('viewer-1');

    expect(offers()).toBe(2);
    expect(manager.statuses).toHaveLength(1);
    manager.stopAll();
  });
});

async function connectedViewer(
  onChat: (peerId: string, message: { sender: string; text: string }) => void = vi.fn(),
) {
  let signalingUp = true;
  const sendSignal = vi.fn<(message: ClientMessage) => void>((message) => {
    if (!signalingUp) throw new Error('Signaling is not connected.');
    void message;
  });
  const manager = new PresenterConnectionManager({
    sendSignal,
    onStatus: vi.fn(),
    onChat,
    diagnostics: new DiagnosticsCollector(),
  });
  await manager.configure(iceConfiguration, 'text', 'adaptive', 'auto');
  manager.setViewerDisplayName('viewer-1', 'June');
  await manager.addApprovedViewer('viewer-1');
  const sentOffers = () => sendSignal.mock.calls.flatMap(([message], index) =>
    message.type === 'signal:offer' && sendSignal.mock.results[index]?.type === 'return' ? [message] : []);
  return {
    manager,
    /** Offers that reached signaling. */
    offers: () => sentOffers().length,
    /** The ones among them that restart ICE. */
    restartOffers: () => sentOffers().filter((offer) => offer.iceRestart).length,
    setSignalingUp: (up: boolean) => {
      signalingUp = up;
    },
  };
}

function createManager(
  onChat: (peerId: string, message: { sender: string; text: string }) => void = vi.fn(),
): PresenterConnectionManager {
  return new PresenterConnectionManager({
    sendSignal: vi.fn(),
    onStatus: vi.fn(),
    onChat,
    diagnostics: new DiagnosticsCollector(),
  });
}

function streamWith(track: MediaStreamTrack, audio?: MediaStreamTrack): MediaStream {
  return {
    getVideoTracks: () => [track],
    getAudioTracks: () => (audio ? [audio] : []),
  } as unknown as MediaStream;
}

function videoTrack(id: string): MediaStreamTrack {
  return { id, kind: 'video' } as MediaStreamTrack;
}

function audioTrack(id: string): MediaStreamTrack {
  return { id, kind: 'audio' } as MediaStreamTrack;
}

function activeConnection(): FakePeerConnection {
  const connection = FakePeerConnection.instances[0];
  if (!connection) throw new Error('Expected an active peer connection.');
  return connection;
}

class FakeSender {
  static setParametersGate: Promise<void> | null = null;

  readonly setParameters = vi.fn<(parameters: RTCRtpSendParameters) => Promise<void>>(
    async (parameters) => {
      this.#parameters = copyParameters(parameters);
      await FakeSender.setParametersGate;
    },
  );
  readonly replaceTrack = vi.fn<(track: MediaStreamTrack | null) => Promise<void>>(
    (track) => {
      this.track = track;
      return Promise.resolve();
    },
  );
  public track: MediaStreamTrack | null = null;
  #parameters = { encodings: [{}] } as RTCRtpSendParameters;

  public getParameters(): RTCRtpSendParameters {
    return copyParameters(this.#parameters);
  }

  public parameters(): RTCRtpSendParameters {
    return copyParameters(this.#parameters);
  }
}

function deferred(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((fulfill) => {
    resolve = fulfill;
  });
  return { promise, resolve };
}

class FakeDataChannel {
  readyState: RTCDataChannelState = 'open';
  readonly bufferedAmount = 0;
  readonly sent: string[] = [];
  onmessage: ((event: MessageEvent<unknown>) => void) | null = null;
  onopen: (() => void) | null = null;

  public constructor(public readonly label: string) {}

  public send(payload: string): void {
    this.sent.push(payload);
  }

  public open(): void {
    this.readyState = 'open';
    this.onopen?.();
  }

  public receive(payload: string): void {
    this.onmessage?.({ data: payload } as MessageEvent<unknown>);
  }
}

class FakePeerConnection {
  static readonly instances: FakePeerConnection[] = [];
  static failDataChannel = false;

  readonly videoSender = new FakeSender();
  readonly audioSenders: FakeSender[] = [];
  chatChannel!: FakeDataChannel;
  connectionState: RTCPeerConnectionState = 'new';
  iceConnectionState: RTCIceConnectionState = 'new';
  signalingState: RTCSignalingState = 'stable';
  remoteDescription: RTCSessionDescription | null = null;
  onicecandidate: ((event: RTCPeerConnectionIceEvent) => void) | null = null;
  onconnectionstatechange: (() => void) | null = null;
  oniceconnectionstatechange: (() => void) | null = null;
  onsignalingstatechange: (() => void) | null = null;

  public constructor() {
    FakePeerConnection.instances.push(this);
  }

  public createDataChannel(label: string): RTCDataChannel {
    if (FakePeerConnection.failDataChannel) throw new Error('channel setup failed');
    this.chatChannel = new FakeDataChannel(label);
    return this.chatChannel as unknown as RTCDataChannel;
  }

  public addTransceiver(trackOrKind?: MediaStreamTrack | string): RTCRtpTransceiver {
    this.videoSender.track = typeof trackOrKind === 'string' ? null : trackOrKind ?? null;
    return { sender: this.videoSender } as unknown as RTCRtpTransceiver;
  }

  public addTrack(track: MediaStreamTrack): RTCRtpSender {
    const sender = new FakeSender();
    sender.track = track;
    this.audioSenders.push(sender);
    return sender as unknown as RTCRtpSender;
  }

  public removeTrack(sender: RTCRtpSender): void {
    (sender as unknown as FakeSender).track = null;
  }

  readonly restartIce = vi.fn();
  readonly getConfiguration = () => ({ iceTransportPolicy: 'relay' });
  readonly setConfiguration = vi.fn();
  readonly setRemoteDescription = vi.fn((description: RTCSessionDescriptionInit) => {
    this.remoteDescription = description as RTCSessionDescription;
    this.signalingState = 'stable';
    return Promise.resolve();
  });

  public currentLocalDescription: RTCSessionDescriptionInit | null = null;

  public createOffer(): Promise<RTCSessionDescriptionInit> {
    return Promise.resolve({ type: 'offer', sdp: 'v=0' });
  }

  public setLocalDescription(): Promise<void> {
    this.signalingState = 'have-local-offer';
    return Promise.resolve();
  }

  public addIceCandidate(): Promise<void> {
    return Promise.resolve();
  }

  /** Moves the connection to a new state the way the browser reports it. */
  public transitionTo(state: RTCPeerConnectionState): void {
    this.connectionState = state;
    this.onconnectionstatechange?.();
  }

  /** Chrome says so with this one event. `close()` says nothing at all. */
  public closeByBrowser({ silently = false } = {}): void {
    this.close();
    if (!silently) this.onsignalingstatechange?.();
  }

  public getStats(): Promise<RTCStatsReport> {
    return Promise.resolve(new Map() as unknown as RTCStatsReport);
  }

  public close(): void {
    this.connectionState = 'closed';
    this.signalingState = 'closed';
  }
}

function copyParameters(parameters: RTCRtpSendParameters): RTCRtpSendParameters {
  return {
    ...parameters,
    encodings: parameters.encodings.map((encoding) => ({ ...encoding })),
  };
}
