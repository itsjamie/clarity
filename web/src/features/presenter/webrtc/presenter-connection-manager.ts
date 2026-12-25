import { applyAudioPriority } from '@/lib/webrtc/audio-priority';
import { audioLimit, audioRateTransition, type AudioRate } from '@/lib/webrtc/audio-rate-machine';
import type { StageSignal, ChatMessage, ClientMessage, IceConfiguration } from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
import {
  CHAT_CHANNEL_LABEL,
  CHAT_MAX_QUEUED_MESSAGES,
  decodeChatMessage,
  encodeChatMessage,
  relayChatPayload,
  trySendChatPayload,
} from '@/lib/chat/chat-channel';
import { GUEST_NAME } from '@/lib/chat/chat-log';
import type { DiagnosticsCollector } from '@/lib/diagnostics/diagnostics-collector';
import { forceRelayEnabled } from '@/lib/settings/app-settings';
import { MAX_PENDING_CANDIDATES, toRtcIceServers, updateIceServers } from '@/lib/webrtc/ice-servers';
import {
  CodecCapabilityService,
  checkLocalCodecs,
  type CodecMode,
} from '@/lib/webrtc/codec-capability-service';
import {
  QualityAdaptationController,
  type AdaptationDecision,
} from '@/lib/webrtc/quality-adaptation';
import type {
  CaptureMode,
  EncodingProfile,
  QualityStrategy,
} from '@/lib/webrtc/profiles';
import { SenderParameterController } from '@/lib/webrtc/sender-parameter-controller';
import {
  WebRtcStatsCollector,
  type WebRtcMetrics,
} from '@/lib/webrtc/stats-collector';
import {
  GOOD_CONNECTION,
  atBestLevel,
  isWeak,
  strengthTransition,
  type ConnectionStrength,
} from './connection-strength-machine';
import {
  RECOVERY_GRACE_MS,
  recoveryTransition,
  type PeerRecovery,
  type PeerRecoveryEvent,
  type RestartSource,
} from './peer-recovery-machine';

export interface PresenterPeerStatus {
  peerId: string;
  connectionState: RTCPeerConnectionState;
  iceState: RTCIceConnectionState;
  signalingState: RTCSignalingState;
  profile: EncodingProfile;
  metrics?: WebRtcMetrics;
  /** Why they do not get the best quality, or `null` while they do. */
  qualityNote: string | null;
  /** The connection to them holds the picture back. */
  weak: boolean;
  iceRestartCount: number;
  recovery: PeerRecovery;
}

interface PresenterConnectionManagerOptions {
  sendSignal: (message: ClientMessage) => void;
  onStatus: (status: PresenterPeerStatus) => void;
  onStage?: (viewer: { peerId: string; name: string }, signal: StageSignal) => void;
  onChat: (peerId: string, message: ChatMessage) => void;
  diagnostics: DiagnosticsCollector;
}

interface PeerEntry {
  audioRate: AudioRate;
  peerId: string;
  connection: RTCPeerConnection;
  videoSender: RTCRtpSender;
  audioSender: RTCRtpSender | null;
  chat: RTCDataChannel | null;
  /** Chat for a viewer whose channel is still opening. */
  queuedChat: string[];
  negotiatedWithTrack: boolean;
  mode: CaptureMode;
  queuedCandidates: RTCIceCandidateInit[];
  stats: WebRtcStatsCollector;
  adaptation: QualityAdaptationController;
  strength: ConnectionStrength;
  profile: EncodingProfile;
  iceRestartCount: number;
  recovery: PeerRecovery;
  /** The grace-window timer, armed and cleared only by recovery effects. */
  graceTimer: number | null;
  metrics?: WebRtcMetrics;
}

interface SourceReplacementSnapshot {
  entry: PeerEntry;
  videoTrack: MediaStreamTrack | null;
  audioSender: RTCRtpSender | null;
  audioTrack: MediaStreamTrack | null;
  negotiatedWithTrack: boolean;
  mode: CaptureMode;
  adaptation: QualityAdaptationController;
  strength: ConnectionStrength;
  profile: EncodingProfile;
  videoParameters: RTCRtpSendParameters;
}

export class PresenterConnectionManager {
  readonly #options: PresenterConnectionManagerOptions;
  readonly #entries = new Map<string, PeerEntry>();
  readonly #creating = new Map<string, Promise<void>>();
  readonly #approvedViewerIds = new Set<string>();
  readonly #displayNames = new Map<string, string | null>();
  readonly #senderParameters = new SenderParameterController();
  readonly #codecs = new CodecCapabilityService();
  #source: MediaStream | null = null;
  #iceConfiguration: IceConfiguration | null = null;
  #mode: CaptureMode = 'text';
  #qualityStrategy: QualityStrategy = 'adaptive';
  #codecMode: CodecMode = 'auto';

  public constructor(options: PresenterConnectionManagerOptions) {
    this.#options = options;
  }

  public get statuses(): PresenterPeerStatus[] {
    return [...this.#entries.values()].map((entry) => this.#status(entry));
  }

  public async configure(
    iceConfiguration: IceConfiguration,
    mode: CaptureMode,
    strategy: QualityStrategy,
    codec: CodecMode,
  ): Promise<void> {
    const strategyChanged = this.#qualityStrategy !== strategy;
    if (iceConfiguration !== this.#iceConfiguration) {
      for (const { connection } of this.#entries.values()) {
        if (!updateIceServers(connection, iceConfiguration)) {
          this.#options.diagnostics.record('ice.refresh-failed', {});
        }
      }
    }
    this.#iceConfiguration = iceConfiguration;
    this.#mode = mode;
    this.#qualityStrategy = strategy;
    this.#codecMode = codec;
    if (!strategyChanged) return;
    await Promise.all(
      [...this.#entries.values()].map((entry) => this.#applyStrategy(entry, strategy)),
    );
  }

  public async setSource(stream: MediaStream): Promise<string[]> {
    let failures: string[] = [];
    if (this.#entries.size > 0) {
      failures = await this.replaceSource(stream);
    } else {
      this.#source = stream;
    }
    for (const peerId of this.#approvedViewerIds) {
      await this.#ensurePeer(peerId);
    }
    return failures;
  }

  public async addApprovedViewer(peerId: string): Promise<void> {
    this.#approvedViewerIds.add(peerId);
    await this.#ensurePeer(peerId);
  }

  /** A resumed viewer no longer has the transport that answered our offer. */
  public async replaceViewerConnection(peerId: string): Promise<void> {
    const entry = this.#entries.get(peerId);
    if (entry) await this.#rebuild(entry);
    else await this.#ensurePeer(peerId);
  }

  public setViewerDisplayName(peerId: string, displayName: string | null): void {
    this.#displayNames.set(peerId, displayName);
  }

  public removeViewer(peerId: string): void {
    this.#approvedViewerIds.delete(peerId);
    this.#displayNames.delete(peerId);
    const entry = this.#entries.get(peerId);
    if (!entry) return;
    this.#discardEntry(entry);
  }

  #discardEntry(entry: PeerEntry): void {
    this.#cancelGrace(entry);
    entry.stats.stop();
    if (entry.chat) {
      entry.chat.onmessage = null;
      entry.chat.onopen = null;
      entry.chat = null;
    }
    entry.connection.onicecandidate = null;
    entry.connection.oniceconnectionstatechange = null;
    entry.connection.onconnectionstatechange = null;
    entry.connection.onsignalingstatechange = null;
    entry.connection.close();
    entry.queuedCandidates.length = 0;
    if (this.#entries.get(entry.peerId) === entry) this.#entries.delete(entry.peerId);
    this.#options.diagnostics.record('peer.removed', { peerId: entry.peerId });
  }

  public sendChat(message: ChatMessage): void {
    this.#deliverChat(encodeChatMessage(message));
  }

  /**
   * Sends a chat envelope to every viewer but its sender. The room counts a
   * viewer in before their channel is open, so they get it once it is.
   */
  #deliverChat(payload: string, fromPeerId = ''): void {
    const entries = [...this.#entries.values()];
    relayChatPayload(entries.map((entry) => [entry.peerId, entry.chat] as const), fromPeerId, payload);
    for (const { chat, queuedChat } of entries) {
      if (chat?.readyState === 'connecting' && queuedChat.length < CHAT_MAX_QUEUED_MESSAGES) queuedChat.push(payload);
    }
  }

  /** A marker is only of use at once, so nobody gets an old one. */
  public sendMarker(marker: Extract<StageSignal, {kind: 'marker'}>): void {
    const payload = JSON.stringify(marker);
    for (const entry of this.#entries.values()) {
      trySendChatPayload(entry.chat, payload);
    }
  }

  public async applyAnswer(peerId: string, sdp: string): Promise<void> {
    const entry = this.#entries.get(peerId);
    if (!entry) return;
    // No offer is outstanding, so this answers one already answered;
    // applying it again would fail or desynchronize the ICE credentials.
    if (entry.connection.signalingState !== 'have-local-offer') return;
    await entry.connection.setRemoteDescription({ type: 'answer', sdp });
    for (const candidate of entry.queuedCandidates.splice(0)) {
      await entry.connection.addIceCandidate(candidate);
    }
    await this.#recover(entry, {
      type: 'ANSWERED',
      connected: entry.connection.connectionState === 'connected',
    });
  }

  public async addRemoteCandidate(peerId: string, candidate: RTCIceCandidateInit): Promise<void> {
    const entry = this.#entries.get(peerId);
    if (!entry) return;
    if (!entry.connection.remoteDescription) {
      if (entry.queuedCandidates.length < MAX_PENDING_CANDIDATES) entry.queuedCandidates.push(candidate);
    } else {
      await entry.connection.addIceCandidate(candidate);
    }
  }

  /**
   * Asks for an ICE restart of one viewer's connection. A recovery already
   * under way for that viewer absorbs the request instead of racing it.
   */
  public async restartIce(peerId: string, source: RestartSource = 'manual'): Promise<void> {
    const entry = this.#entries.get(peerId);
    if (entry) await this.#recover(entry, { type: 'RESTART', source });
  }

  /**
   * Signaling is back: restarts that could not be signaled while it was down,
   * and connections that failed meanwhile, are retried.
   */
  public async resumeRecovery(): Promise<void> {
    await Promise.all(
      [...this.#entries.values()].map((entry) =>
        this.#recover(entry, {
          type: 'SIGNALING_RESTORED',
          failed: entry.connection.connectionState === 'failed',
        }),
      ),
    );
  }

  public async replaceSource(stream: MediaStream, signal?: AbortSignal): Promise<string[]> {
    const videoTrack = stream.getVideoTracks()[0];
    if (!videoTrack) throw new Error('The replacement source has no video track.');
    const audioTrack = stream.getAudioTracks()[0] ?? null;
    const failures = new Set<string>();
    const replacements: SourceReplacementSnapshot[] = [];
    for (const entry of this.#entries.values()) {
      signal?.throwIfAborted();
      const snapshot = this.#sourceSnapshot(entry);
      replacements.push(snapshot);
      try {
        let needsOffer = !entry.negotiatedWithTrack;
        await entry.videoSender.replaceTrack(videoTrack);
        signal?.throwIfAborted();
        if (entry.audioSender) {
          await entry.audioSender.replaceTrack(audioTrack);
        } else if (audioTrack) {
          entry.audioSender = entry.connection.addTrack(audioTrack, stream);
          needsOffer = true;
        }
        if (needsOffer) {
          signal?.throwIfAborted();
          // A peer born in an idle room negotiated its media section without
          // a track; re-offer so the session is negotiated against the real
          // source and its stream ids, like a peer created mid-share.
          await this.#negotiate(entry, false);
          entry.negotiatedWithTrack = true;
        }
        entry.audioRate = { kind: 'full' };
        if (entry.audioSender && audioTrack) await applyAudioPriority(entry.audioSender, audioLimit(entry.audioRate));
        if (entry.mode === this.#mode) {
          entry.adaptation.reset();
        } else {
          entry.mode = this.#mode;
          const limit = entry.adaptation.videoLimit;
          entry.adaptation = new QualityAdaptationController(
            entry.mode,
            this.#qualityStrategy,
          );
          entry.adaptation.videoLimit = limit;
          entry.profile = entry.adaptation.profile;
          const result = await this.#senderParameters.apply(entry.videoSender, entry.profile);
          this.#options.diagnostics.record('quality.mode-changed', {
            peerId: entry.peerId,
            profile: entry.profile.id,
            unsupportedParameters: result.unsupported,
          });
        }
        this.#judgeConnection(entry);
        this.#emit(entry);
      } catch {
        failures.add(entry.peerId);
        break;
      }
    }
    signal?.throwIfAborted();
    if (failures.size === 0) {
      this.#source = stream;
      return [];
    }
    for (const snapshot of replacements.reverse()) {
      signal?.throwIfAborted();
      try {
        await this.#rollbackSource(snapshot, signal);
      } catch {
        signal?.throwIfAborted();
        failures.add(snapshot.entry.peerId);
        this.#options.diagnostics.record('source.rollback-failed', {
          peerId: snapshot.entry.peerId,
        });
        // Never leave a live entry pointing at the replacement stream that the
        // capture manager is about to stop. Rebuild it from the old source.
        this.#discardEntry(snapshot.entry);
        if (
          this.#approvedViewerIds.has(snapshot.entry.peerId) &&
          !this.#entries.has(snapshot.entry.peerId)
        ) {
          try {
            await this.#createPeer(snapshot.entry.peerId);
          } catch {
            this.#options.diagnostics.record('peer.rebuild-failed', {
              peerId: snapshot.entry.peerId,
            });
          }
        }
      }
    }
    return [...failures];
  }

  #sourceSnapshot(entry: PeerEntry): SourceReplacementSnapshot {
    return {
      entry,
      videoTrack: entry.videoSender.track,
      audioSender: entry.audioSender,
      audioTrack: entry.audioSender?.track ?? null,
      negotiatedWithTrack: entry.negotiatedWithTrack,
      mode: entry.mode,
      adaptation: entry.adaptation.clone(),
      strength: entry.strength,
      profile: entry.profile,
      videoParameters: entry.videoSender.getParameters(),
    };
  }

  async #rollbackSource(snapshot: SourceReplacementSnapshot, signal?: AbortSignal): Promise<void> {
    const { entry } = snapshot;
    if (this.#entries.get(entry.peerId) !== entry) return;
    await entry.videoSender.replaceTrack(snapshot.videoTrack);
    signal?.throwIfAborted();
    const audioSenderChanged = entry.audioSender !== snapshot.audioSender;
    if (audioSenderChanged) {
      if (entry.audioSender) entry.connection.removeTrack(entry.audioSender);
      entry.audioSender = snapshot.audioSender;
    }
    await snapshot.audioSender?.replaceTrack(snapshot.audioTrack);
    signal?.throwIfAborted();
    const negotiationChanged =
      audioSenderChanged || entry.negotiatedWithTrack !== snapshot.negotiatedWithTrack;
    entry.negotiatedWithTrack = snapshot.negotiatedWithTrack;
    entry.mode = snapshot.mode;
    entry.adaptation = snapshot.adaptation;
    entry.strength = snapshot.strength;
    entry.profile = snapshot.profile;
    await entry.videoSender.setParameters(snapshot.videoParameters);
    signal?.throwIfAborted();
    if (negotiationChanged) await this.#negotiate(entry, false);
    this.#emit(entry);
  }

  public async pauseSource(): Promise<string[]> {
    const failures: string[] = [];
    for (const entry of this.#entries.values()) {
      try {
        await entry.videoSender.replaceTrack(null);
        await entry.audioSender?.replaceTrack(null);
        this.#emit(entry);
      } catch {
        failures.push(entry.peerId);
      }
    }
    this.#source = null;
    return failures;
  }

  public stopAll(): void {
    for (const peerId of [...this.#entries.keys()]) this.removeViewer(peerId);
    this.#approvedViewerIds.clear();
    this.#source = null;
  }

  async #createPeer(peerId: string, recovery: PeerRecovery = { kind: 'healthy' }): Promise<void> {
    if (!this.#iceConfiguration || !this.#approvedViewerIds.has(peerId)) return;
    const connection = new RTCPeerConnection({
      iceServers: toRtcIceServers(this.#iceConfiguration),
      bundlePolicy: 'max-bundle',
      rtcpMuxPolicy: 'require',
      iceTransportPolicy: forceRelayEnabled() ? 'relay' : 'all',
    });
    // The chat channel is created before negotiation so it rides the first
    // offer; its label and JSON envelope match the native engine.
    const videoTrack = this.#source?.getVideoTracks()[0] ?? null;
    // Without a source (idle room) a track-less sendonly transceiver keeps
    // the media section ready, so starting a share never renegotiates.
    let chat: RTCDataChannel;
    const queuedChat: string[] = [];
    let transceiver: RTCRtpTransceiver;
    try {
      chat = connection.createDataChannel(CHAT_CHANNEL_LABEL);
      chat.onmessage = (event: MessageEvent<unknown>) => {
        if (this.#entries.get(peerId)?.chat === chat) this.#onChatPayload(peerId, event.data);
      };
      chat.onopen = () => {
        for (const payload of queuedChat.splice(0)) trySendChatPayload(chat, payload);
      };
      transceiver = videoTrack && this.#source
        ? connection.addTransceiver(videoTrack, { direction: 'sendonly', streams: [this.#source] })
        : connection.addTransceiver('video', { direction: 'sendonly' });
    } catch (error) {
      connection.close();
      throw error;
    }
    try {
      await this.#codecs.applyPreference(transceiver, this.#codecMode);
    } catch (error) {
      connection.close();
      throw error;
    }
    if (!this.#approvedViewerIds.has(peerId)) {
      connection.close();
      return;
    }
    const audioTrack = this.#source?.getAudioTracks()[0];
    let audioSender: RTCRtpSender | null;
    try {
      audioSender = audioTrack && this.#source
        ? connection.addTrack(audioTrack, this.#source)
        : null;
    } catch (error) {
      connection.close();
      throw error;
    }
    const adaptation = new QualityAdaptationController(this.#mode, this.#qualityStrategy);
    const entry: PeerEntry = {
      audioRate: { kind: 'full' },
      peerId,
      connection,
      videoSender: transceiver.sender,
      audioSender,
      chat,
      queuedChat,
      negotiatedWithTrack: videoTrack !== null,
      mode: this.#mode,
      queuedCandidates: [],
      stats: new WebRtcStatsCollector(connection, 'outbound', (metrics) =>
        void this.#onMetrics(entry, metrics),
      ),
      adaptation,
      strength: GOOD_CONNECTION,
      profile: adaptation.profile,
      iceRestartCount: 0,
      recovery,
      graceTimer: null,
    };
    this.#entries.set(peerId, entry);
    connection.onicecandidate = ({ candidate }) => {
      if (!candidate || !this.#entryIsActive(entry)) return;
      const value = candidate.toJSON();
      try {
        this.#options.sendSignal({
          type: 'signal:ice-candidate',
          protocolVersion: PROTOCOL_VERSION,
          requestId: crypto.randomUUID(),
          destinationPeerId: peerId,
          candidate: value.candidate ?? '',
          sdpMid: value.sdpMid ?? null,
          sdpMLineIndex: value.sdpMLineIndex ?? null,
        });
      } catch {
        // The server is out of reach. If the connection needed this candidate it fails, and is restarted.
      }
    };
    connection.onconnectionstatechange = () => {
      this.#emit(entry);
      if (connection.connectionState === 'failed') {
        void this.#recover(entry, { type: 'RESTART', source: 'failure' });
      } else if (connection.connectionState === 'connected') {
        void this.#recover(entry, { type: 'CONNECTED' });
      }
    };
    connection.oniceconnectionstatechange = () => this.#emit(entry);
    // The only event of a connection that the browser closes itself.
    connection.onsignalingstatechange = () => {
      if (connection.signalingState === 'closed') void this.#recover(entry, { type: 'CLOSED' });
    };
    try {
      await this.#senderParameters.apply(entry.videoSender, entry.profile);
      if (!this.#entryIsActive(entry)) return;
      await this.#negotiate(entry, false);
      if (!this.#entryIsActive(entry)) return;
    } catch (error) {
      if (this.#entries.get(peerId) === entry) {
        this.#discardEntry(entry);
        throw error;
      }
      // Removal while an awaited browser operation was in flight is an
      // intentional cancellation, not a failed peer creation.
      return;
    }
    if (entry.audioSender) await applyAudioPriority(entry.audioSender, audioLimit(entry.audioRate));
    if (!this.#entryIsActive(entry)) return;
    entry.stats.start();
    if (entry.recovery.kind === 'rebuilding') this.#armGrace(entry);
    this.#options.diagnostics.record('peer.created', { peerId });
    this.#emit(entry);
  }

  async #ensurePeer(peerId: string, recovery?: PeerRecovery): Promise<void> {
    if (!this.#approvedViewerIds.has(peerId) || !this.#iceConfiguration) return;
    const existing = this.#creating.get(peerId);
    if (existing) {
      await existing;
      if (this.#approvedViewerIds.has(peerId) && !this.#entries.has(peerId)) {
        await this.#ensurePeer(peerId);
      }
      return;
    }
    if (this.#entries.has(peerId)) return;
    const creation = this.#createPeer(peerId, recovery).finally(() => {
      if (this.#creating.get(peerId) === creation) this.#creating.delete(peerId);
    });
    this.#creating.set(peerId, creation);
    await creation;
    if (this.#approvedViewerIds.has(peerId) && !this.#entries.has(peerId)) {
      await this.#ensurePeer(peerId);
    }
  }

  #entryIsActive(entry: PeerEntry): boolean {
    return this.#approvedViewerIds.has(entry.peerId) && this.#entries.get(entry.peerId) === entry;
  }

  async #negotiate(entry: PeerEntry, iceRestart: boolean): Promise<void> {
    // A browser may rotate the bundled ICE generation on an ordinary
    // re-offer after setConfiguration. Native viewers need the same signal
    // as for a requested restart to apply their refreshed relay settings.
    const previous = entry.connection.currentLocalDescription?.sdp.match(/^a=ice-ufrag:(\S+)/mu)?.[1];
    const offer = await entry.connection.createOffer({ iceRestart });
    checkLocalCodecs(offer);
    const next = offer.sdp?.match(/^a=ice-ufrag:(\S+)/mu)?.[1];
    const implicitRestart = !iceRestart && !!previous && !!next && previous !== next;
    if (!this.#entryIsActive(entry)) return;
    await entry.connection.setLocalDescription(offer);
    if (!this.#entryIsActive(entry)) return;
    if (implicitRestart) entry.iceRestartCount += 1;
    this.#options.sendSignal({
      type: 'signal:offer',
      protocolVersion: PROTOCOL_VERSION,
      requestId: crypto.randomUUID(),
      destinationPeerId: entry.peerId,
      sdp: offer.sdp ?? '',
      iceRestart: iceRestart || implicitRestart,
    });
  }

  async #onMetrics(entry: PeerEntry, metrics: WebRtcMetrics): Promise<void> {
    if (!this.#entryIsActive(entry)) return;
    const { peerId, audioSender } = entry;
    if (audioSender?.track) {
      const previous = entry.audioRate;
      const next = audioRateTransition(
        previous,
        this.#qualityStrategy === 'adaptive' && entry.profile.level === 'low',
        metrics.availableOutgoingBitrate,
        performance.now(),
      );
      if (audioLimit(previous) !== audioLimit(next)) {
        const applied = await applyAudioPriority(audioSender, audioLimit(next));
        if (!this.#entryIsActive(entry) || entry.audioRate !== previous) return;
        if (!applied && previous.kind === 'reduced') {
          entry.metrics = metrics;
          this.#emit(entry);
          return;
        }
        if (applied) entry.audioRate = next;
      } else {
        entry.audioRate = next;
      }
    }
    const decision: AdaptationDecision = entry.adaptation.evaluate(metrics, performance.now());
    this.#judgeConnection(entry, decision);
    entry.metrics = metrics;
    const changed = entry.profile !== decision.profile;
    entry.profile = decision.profile;
    if (changed) {
      const result = await this.#senderParameters.apply(entry.videoSender, decision.profile);
      if (!this.#entryIsActive(entry) || entry.profile !== decision.profile) return;
      this.#options.diagnostics.record('quality.changed', {
        peerId,
        profile: decision.profile.id,
        limitation: decision.limitation,
        unsupportedParameters: result.unsupported,
      });
    }
    this.#emit(entry);
  }

  async #applyStrategy(entry: PeerEntry, strategy: QualityStrategy): Promise<void> {
    if (strategy === 'fixed' && entry.audioSender) {
      entry.audioRate = { kind: 'full' };
      await applyAudioPriority(entry.audioSender, audioLimit(entry.audioRate));
      if (!this.#entryIsActive(entry) || this.#qualityStrategy !== strategy) return;
    }
    entry.adaptation.setStrategy(strategy);
    entry.profile = strategy === 'fixed'
      ? entry.adaptation.setFixedProfile(0)
      : entry.adaptation.profile;
    this.#judgeConnection(entry);
    const result = await this.#senderParameters.apply(entry.videoSender, entry.profile);
    if (!this.#entryIsActive(entry) || this.#qualityStrategy !== strategy) return;
    this.#options.diagnostics.record('quality.strategy-changed', {
      peerId: entry.peerId,
      profile: entry.profile.id,
      strategy,
      unsupportedParameters: result.unsupported,
    });
    this.#emit(entry);
  }

  /** After a measurement, or without one when the measurements start over. */
  #judgeConnection(entry: PeerEntry, decision?: AdaptationDecision): void {
    const best = atBestLevel(entry.adaptation);
    entry.strength = strengthTransition(entry.strength, decision
      ? { type: 'MEASURED', changed: decision.changed, limitation: decision.limitation, best }
      : { type: 'RESTARTED', best });
  }

  /**
   * Applies one recovery event to a peer and performs its effects. Whatever
   * happens to a closed connection, that it is closed is what counts.
   */
  async #recover(entry: PeerEntry, happened: PeerRecoveryEvent): Promise<void> {
    if (!this.#entryIsActive(entry)) return;
    const from = entry.recovery;
    const event = entry.connection.signalingState === 'closed' ? { type: 'CLOSED' } as const : happened;
    const { state, effects } = recoveryTransition(from, event);
    entry.recovery = state;
    if (state === from) return;
    this.#emit(entry);
    for (const effect of effects) {
      switch (effect) {
        case 'arm-grace':
          this.#armGrace(entry);
          break;
        case 'cancel-grace':
          this.#cancelGrace(entry);
          break;
        case 'offer-ice-restart':
          await this.#offerIceRestart(entry);
          break;
        case 'rebuild':
          await this.#rebuild(entry);
          break;
      }
    }
  }

  async #offerIceRestart(entry: PeerEntry): Promise<void> {
    entry.iceRestartCount += 1;
    try {
      if (this.#iceConfiguration) updateIceServers(entry.connection, this.#iceConfiguration);
      entry.connection.restartIce();
      await this.#negotiate(entry, true);
    } catch {
      // Typically signaling is down; the restart resumes once it is back.
      await this.#recover(entry, { type: 'OFFER_UNSENT' });
      return;
    }
    this.#emit(entry);
  }

  /**
   * Replaces a connection an ICE restart could not recover with a fresh one
   * for the same viewer, keeping its approval and server-known name.
   */
  async #rebuild(entry: PeerEntry): Promise<void> {
    const { peerId } = entry;
    this.#discardEntry(entry);
    try {
      await this.#ensurePeer(peerId, { kind: 'rebuilding' });
    } catch {
      // The snapshot on the next authentication recreates it.
      this.#options.diagnostics.record('peer.rebuild-failed', { peerId });
    }
  }

  #armGrace(entry: PeerEntry): void {
    this.#cancelGrace(entry);
    entry.graceTimer = window.setTimeout(() => {
      entry.graceTimer = null;
      void this.#recover(entry, {
        type: 'GRACE_ELAPSED',
        failed: entry.connection.connectionState === 'failed',
      });
    }, RECOVERY_GRACE_MS);
  }

  #cancelGrace(entry: PeerEntry): void {
    if (entry.graceTimer === null) return;
    window.clearTimeout(entry.graceTimer);
    entry.graceTimer = null;
  }

  #onChatPayload(fromPeerId: string, payload: unknown): void {
    const message = decodeChatMessage(payload);
    if (!message) {
      if (typeof payload === 'string' && payload.length <= 256) {
        try {
          const signal = JSON.parse(payload) as StageSignal;
          if (signal?.kind === 'videoLimit' && typeof signal.reduced === 'boolean') {
            const entry = this.#entries.get(fromPeerId);
            if (entry) entry.adaptation.videoLimit = signal.reduced ? 'reduced' : 'normal';
            // Coalesce requests until the next stats tick. A peer cannot
            // cause one encoder reconfiguration per incoming message.
            return;
          }
          if (signal?.kind === 'firstFrame' || (signal?.kind === 'point' &&
            [signal.x, signal.y].every(value => Number.isInteger(value) && value >= 0 && value <= 65535))) {
            this.#options.onStage?.({ peerId: fromPeerId, name: this.#displayNames.get(fromPeerId) ?? GUEST_NAME }, signal);
            return;
          }
        } catch { /* Unknown payload. */ }
      }
      this.#options.diagnostics.record('chat.dropped', { peerId: fromPeerId });
      return;
    }
    // The envelope's sender field is client-asserted, so the relay hub stamps
    // it with the server-known display name of the peer the payload arrived
    // from; a viewer cannot speak as the presenter or another viewer.
    const stamped: ChatMessage = {
      sender: this.#displayNames.get(fromPeerId) ?? GUEST_NAME,
      text: message.text,
    };
    this.#deliverChat(encodeChatMessage(stamped), fromPeerId);
    this.#options.onChat(fromPeerId, stamped);
  }

  #emit(entry: PeerEntry): void {
    if (!this.#entryIsActive(entry)) return;
    this.#options.onStatus(this.#status(entry));
  }

  #status(entry: PeerEntry): PresenterPeerStatus {
    return {
      peerId: entry.peerId,
      connectionState: entry.connection.connectionState,
      iceState: entry.connection.iceConnectionState,
      signalingState: entry.connection.signalingState,
      profile: entry.profile,
      qualityNote: entry.adaptation.note,
      weak: isWeak(entry.strength),
      iceRestartCount: entry.iceRestartCount,
      recovery: entry.recovery,
      metrics: entry.metrics,
    };
  }
}
