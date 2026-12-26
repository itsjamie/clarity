import type { StageSignal, ChatMessage, ClientMessage, IceConfiguration } from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
import {
  CHAT_CHANNEL_LABEL,
  CHAT_MAX_BUFFERED_BYTES,
  CHAT_MAX_QUEUED_MESSAGES,
  chatPayloadBytes,
  decodeChatMessage,
  encodeChatMessage,
  trySendChatPayload,
} from '@/lib/chat/chat-channel';
import { forceRelayEnabled } from '@/lib/settings/app-settings';
import { checkLocalCodecs, restrictVideoReception } from '@/lib/webrtc/codec-capability-service';
import { MAX_PENDING_CANDIDATES, toRtcIceServers, updateIceServers } from '@/lib/webrtc/ice-servers';
import {
  WebRtcStatsCollector,
  type WebRtcMetrics,
} from '@/lib/webrtc/stats-collector';

interface ViewerPeerConnectionOptions {
  sendSignal: (
    message: Extract<ClientMessage, { type: 'signal:answer' | 'signal:ice-candidate' }>,
  ) => void;
  onStream: (stream: MediaStream) => void;
  onMetrics: (metrics: WebRtcMetrics) => void;
  /** `closed` only when the browser closed the connection, never for `close()`. */
  onState: (connection: RTCPeerConnectionState, ice: RTCIceConnectionState) => void;
  onMarker?: (marker: Extract<StageSignal, {kind: 'marker'}>) => void;
  onChat: (message: ChatMessage) => void;
}

export class ViewerPeerConnection {
  readonly #options: ViewerPeerConnectionOptions;
  #connection: RTCPeerConnection | null = null;
  /** The SDP origin session id of the offer `#connection` answers. */
  #remoteSessionId: string | null = null;
  #iceConfiguration: IceConfiguration | null = null;
  #queuedCandidates: RTCIceCandidateInit[] = [];
  #stats: WebRtcStatsCollector | null = null;
  #stream = new MediaStream();
  #chat: RTCDataChannel | null = null;
  #queuedChat: string[] = [];
  /** The presenter keeps this per connection, so each new one is asked again. */
  #reducedVideo = false;

  public constructor(options: ViewerPeerConnectionOptions) {
    this.#options = options;
  }

  public configure(configuration: IceConfiguration): void {
    if (this.#connection && configuration !== this.#iceConfiguration) {
      updateIceServers(this.#connection, configuration);
    }
    this.#iceConfiguration = configuration;
  }

  public get needsOffer(): boolean {
    return !this.#connection || this.#connection.connectionState === 'closed'
      || this.#connection.connectionState === 'failed';
  }

  /** The current connection's state, for diagnostics; `new` before the first offer. */
  public get connectionState(): RTCPeerConnectionState {
    return this.#connection?.connectionState ?? 'new';
  }

  /**
   * Applies a presenter offer and answers it. An offer either renegotiates
   * the presenter's existing connection (an ICE restart, or an in-place
   * change such as audio added when sharing starts) or comes from a
   * connection the presenter rebuilt after an unrecoverable failure. A
   * rebuilt one carries a new DTLS fingerprint, ICE credentials, and m-line
   * order that the old connection cannot accept, so it gets a fresh
   * connection; an in-place renegotiation must not, or the presenter's live
   * connection would receive an answer it cannot use. The SDP origin's
   * session id tells them apart, as in the native viewer: it is stable across
   * renegotiations of one connection and fresh for a new one.
   */
  public async acceptOffer(presenterPeerId: string, sdp: string, iceRestart = false): Promise<void> {
    const sessionId = sdpSessionId(sdp);
    const sameConnection =
      iceRestart || (sessionId !== null && sessionId === this.#remoteSessionId);
    if (this.#connection && !sameConnection) this.#closeConnection();
    if (sessionId !== null) this.#remoteSessionId = sessionId;
    if (iceRestart && this.#connection && this.#iceConfiguration) {
      updateIceServers(this.#connection, this.#iceConfiguration);
    }
    const connection = this.#connection ?? this.#createConnection(presenterPeerId);
    await connection.setRemoteDescription({ type: 'offer', sdp });
    for (const candidate of this.#queuedCandidates.splice(0)) {
      await connection.addIceCandidate(candidate);
    }
    restrictVideoReception(connection, sdp);
    const answer = await connection.createAnswer();
    checkLocalCodecs(answer);
    await connection.setLocalDescription(answer);
    this.#options.sendSignal({
      type: 'signal:answer',
      protocolVersion: PROTOCOL_VERSION,
      requestId: crypto.randomUUID(),
      destinationPeerId: presenterPeerId,
      sdp: answer.sdp ?? '',
    });
  }

  public async addRemoteCandidate(candidate: RTCIceCandidateInit): Promise<void> {
    if (!this.#connection?.remoteDescription) {
      if (this.#queuedCandidates.length < MAX_PENDING_CANDIDATES) this.#queuedCandidates.push(candidate);
    } else {
      await this.#connection.addIceCandidate(candidate);
    }
  }

  /**
   * Sends a chat envelope, or queues it until the presenter's channel opens.
   * Returns `false` when neither has room for it, so nothing is lost silently.
   */
  public sendChat(message: ChatMessage): boolean {
    return this.#send(encodeChatMessage(message));
  }

  /** Asks the presenter for a smaller picture, or for the best one again. */
  public limitVideo(reduced: boolean): void {
    this.#reducedVideo = reduced;
    this.signal({ kind: 'videoLimit', reduced });
  }

  public signal(signal: Exclude<StageSignal, { kind: 'marker' }>): void {
    if (signal.kind !== 'firstFrame' && this.#chat?.readyState !== 'open') return;
    this.#send(JSON.stringify(signal));
  }

  #send(payload: string): boolean {
    if (this.#chat?.readyState === 'open') return trySendChatPayload(this.#chat, payload);
    // The queue never outgrows what an open channel takes at once.
    const queuedBytes = this.#queuedChat.reduce((sum, queued) => sum + chatPayloadBytes(queued), 0);
    if (
      this.#queuedChat.length >= CHAT_MAX_QUEUED_MESSAGES ||
      queuedBytes + chatPayloadBytes(payload) > CHAT_MAX_BUFFERED_BYTES
    ) {
      return false;
    }
    this.#queuedChat.push(payload);
    return true;
  }

  public close(): void {
    this.#closeConnection();
    this.#remoteSessionId = null;
  }

  #closeConnection(): void {
    this.#stats?.stop();
    this.#stats = null;
    if (this.#chat) {
      this.#chat.onmessage = null;
      this.#chat.onopen = null;
      this.#chat = null;
    }
    const connection = this.#connection;
    if (connection) {
      // A replaced connection must not report its own teardown as the
      // state of the connection that succeeds it.
      connection.onicecandidate = null;
      connection.ontrack = null;
      connection.ondatachannel = null;
      connection.onconnectionstatechange = null;
      connection.oniceconnectionstatechange = null;
      connection.onsignalingstatechange = null;
      connection.close();
    }
    this.#connection = null;
    this.#queuedCandidates = [];
    this.#stream = new MediaStream();
  }

  #createConnection(presenterPeerId: string): RTCPeerConnection {
    if (!this.#iceConfiguration) throw new Error('ICE configuration is unavailable.');
    const connection = new RTCPeerConnection({
      iceServers: toRtcIceServers(this.#iceConfiguration),
      bundlePolicy: 'max-bundle',
      rtcpMuxPolicy: 'require',
      iceTransportPolicy: forceRelayEnabled() ? 'relay' : 'all',
    });
    connection.onicecandidate = ({ candidate }) => {
      if (!candidate) return;
      const value = candidate.toJSON();
      try {
        this.#options.sendSignal({
          type: 'signal:ice-candidate',
          protocolVersion: PROTOCOL_VERSION,
          requestId: crypto.randomUUID(),
          destinationPeerId: presenterPeerId,
          candidate: value.candidate ?? '',
          sdpMid: value.sdpMid ?? null,
          sdpMLineIndex: value.sdpMLineIndex ?? null,
        });
      } catch {
        // The server is out of reach. If the connection needed this candidate it fails, and the
        // presenter's side restarts it.
      }
    };
    connection.ontrack = ({ track }) => this.#adoptTrack(track);
    connection.ondatachannel = ({ channel }) => {
      if (channel.label !== CHAT_CHANNEL_LABEL) return;
      this.#adoptChatChannel(channel);
    };
    const emitState = () =>
      this.#options.onState(connection.connectionState, connection.iceConnectionState);
    connection.onconnectionstatechange = emitState;
    connection.oniceconnectionstatechange = emitState;
    // The only event of a connection that the browser closes itself, which
    // Chrome does when the computer goes to sleep.
    connection.onsignalingstatechange = () => {
      if (connection.signalingState === 'closed') emitState();
    };
    this.#stats = new WebRtcStatsCollector(connection, 'inbound', this.#options.onMetrics);
    this.#stats.start();
    this.#connection = connection;
    return connection;
  }

  /**
   * Accumulates received tracks into the one locally-owned stream. The native
   * presenter signals msid only at the ssrc level, so browsers can deliver
   * audio and video in different remote streams; adopting `event.streams`
   * would let whichever ontrack fired last win and transiently drop a track.
   * The video element follows track changes on the stream, so mutating this
   * stable object is enough and its identity never changes mid-connection.
   */
  #adoptTrack(track: MediaStreamTrack): void {
    const stream = this.#stream;
    if (stream.getTracks().some((existing) => existing.id === track.id)) return;
    // A renegotiation replaces the sender's track; drop the stale one of the
    // same kind so the element does not keep a dead track around.
    for (const existing of stream.getTracks()) {
      if (existing.kind === track.kind) stream.removeTrack(existing);
    }
    stream.addTrack(track);
    track.addEventListener('ended', () => {
      stream.removeTrack(track);
      // close() swaps in a fresh stream; only report on the live one.
      if (stream === this.#stream) this.#options.onStream(stream);
    });
    this.#options.onStream(stream);
  }

  #adoptChatChannel(channel: RTCDataChannel): void {
    this.#chat = channel;
    channel.onmessage = (event: MessageEvent<unknown>) => {
      if (this.#chat !== channel) return;
      const message = decodeChatMessage(event.data);
      if (!message && typeof event.data === 'string' && event.data.length < 1024) {
        try {
          const marker = JSON.parse(event.data) as StageSignal;
          if (marker?.kind === 'marker' && typeof marker.name === 'string' && marker.name.length <= 96 &&
              [marker.x, marker.y].every(value => Number.isInteger(value) && value >= 0 && value <= 65535)) {
            this.#options.onMarker?.(marker);
          }
        } catch { /* Ignore unsupported data-channel payloads. */ }
      }
      if (message) this.#options.onChat(message);
    };
    const flush = () => {
      for (const payload of this.#queuedChat.splice(0)) trySendChatPayload(channel, payload);
      if (this.#reducedVideo) this.signal({ kind: 'videoLimit', reduced: true });
    };
    if (channel.readyState === 'open') {
      flush();
    } else {
      channel.onopen = flush;
    }
  }
}

/**
 * The `<sess-id>` field of the SDP origin (`o=`) line, or `null` when the SDP
 * has no parseable origin.
 */
export function sdpSessionId(sdp: string): string | null {
  const origin = sdp.split(/\r?\n/u).find((line) => line.startsWith('o='));
  return origin?.slice(2).trim().split(/\s+/u)[1] ?? null;
}
