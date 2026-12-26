import { transitionPointer, type PointerState } from '@/lib/webrtc/pointer-machine';
import type {
  ClientMessage,
  RoomSnapshot,
  ServerMessage,
} from '@/generated/protocol';
import { PROTOCOL_VERSION, signalingUrl } from '@/config/environment';
import type { ExternalStateStore } from '@/hooks/use-session-state';
import { fitsChat } from '@/lib/chat/chat-channel';
import { ChatLog, GUEST_NAME, sharingStateSystemLine } from '@/lib/chat/chat-log';
import { DiagnosticsCollector, mediaSummary } from '@/lib/diagnostics/diagnostics-collector';
import { bytesToBase64 } from '@/lib/identity/identity-store';
import { identityStore } from '@/lib/presence/presence-service';
import { SignalingClient } from '@/lib/signaling/signaling-client';
import { IceRefreshScheduler } from '@/lib/webrtc/ice-refresh-scheduler';
import { IceRestartScheduler } from '@/lib/webrtc/ice-restart-scheduler';
import type { WebRtcMetrics } from '@/lib/webrtc/stats-collector';
import { ViewerPeerConnection } from '../webrtc/viewer-peer-connection';
import { observePlayback, type Observation, type Playback } from './playback-machine';
import {
  CLOSED_NAME_EDITOR,
  draftDisplayName,
  NAME_NOT_SAVED,
  nameEditorTransition,
  type NameEditor,
  type NameEditorEvent,
} from './name-editor-machine';
import {
  describeViewerPhase,
  INITIAL_VIEWER_PHASE,
  viewerTransition,
  type ViewerEvent,
  type ViewerPhase,
} from './viewer-machine';

/** The room as it was when this viewer joined; the server sends viewers no later one. */
export interface ViewerRoom {
  expiresAt: string;
  /** Viewers who were already there, this one not counted. */
  othersWatching: number;
}

export interface ViewerSessionState {
  pointer: PointerState;
  /**
   * Where this viewer is: admission, media, presenter, sharing, and its own
   * signaling. The one source for every status the viewer UI shows.
   */
  phase: ViewerPhase;
  nameEditor: NameEditor;
  /** The room as of the last authentication; `null` before the first. */
  room: ViewerRoom | null;
  /** The name the server knows this viewer by. */
  displayName: string | null;
  stream: MediaStream | null;
  metrics: WebRtcMetrics | null;
  /** This viewer asked for a smaller picture. */
  dataSaver: boolean;
}

/** A client message whose error reply names it; every one but the heartbeat. */
type ClientRequest = Extract<ClientMessage, { requestId: string }>;

/**
 * How many sent request ids are remembered to attribute error replies. The
 * server answers within moments, so only the most recent ones matter.
 */
const TRACKED_REQUEST_LIMIT = 256;

const NAME_SEND_FAILED = 'Can’t reach the server. Try again in a moment.';

/**
 * The imperative shell around `viewerTransition` and `nameEditorTransition`:
 * it owns the signaling client, the media connection, and the recovery
 * timers, turns their callbacks into machine events, and performs the effects
 * of state changes. Entering `ended` closes media and signaling for good.
 */
export class ViewerSession implements ExternalStateStore<ViewerSessionState> {
  #playback: Playback = { kind: 'idle' };

  #observe(input: Observation): void {
    if (import.meta.env.VITE_PLAYBACK_METRICS !== 'true') return;
    const [next, events] = observePlayback(this.#playback, input, performance.now());
    this.#playback = next;
    for (const body of events) {
      void fetch('/api/v1/playback', {
        method: 'POST', body, credentials: 'omit', referrerPolicy: 'no-referrer',
        mode: 'cors', redirect: 'error', keepalive: true,
      }).catch(() => undefined);
    }
  }
  public readonly chat = new ChatLog();
  readonly #listeners = new Set<() => void>();
  readonly #diagnostics = new DiagnosticsCollector();
  readonly #roomId: string;
  readonly #viewerSecret: string;
  readonly #recovery = new IceRestartScheduler({
    requestRestart: () => this.#requestRecovery(),
  });
  readonly #credentialRefresh = new IceRefreshScheduler({
    requestRefresh: () => this.#requestIceRefresh(),
  });
  #signaling: SignalingClient | null = null;
  #peer: ViewerPeerConnection | null = null;
  #selfPeerId: string | null = null;
  #presenterPeerId: string | null = null;
  /** Ids of the requests this session sent, oldest first. */
  readonly #sentRequestIds = new Set<string>();
  #state: ViewerSessionState = {
    pointer: { kind: 'enabled' },
    phase: INITIAL_VIEWER_PHASE,
    nameEditor: CLOSED_NAME_EDITOR,
    room: null,
    displayName: null,
    stream: null,
    metrics: null,
    dataSaver: false,
  };

  public constructor(roomId: string, viewerSecret: string) {
    this.#roomId = roomId;
    this.#viewerSecret = viewerSecret;
  }

  public getSnapshot = (): ViewerSessionState => this.#state;

  public subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  public requestAccess(displayName: string | null): void {
    if (this.#signaling || this.#state.phase.kind !== 'idle') return;
    this.#playback = { kind: 'idle' };
    this.#dispatch({ type: 'join' });
    if (typeof MediaStream === 'undefined' || typeof RTCPeerConnection === 'undefined') {
      this.#dispatch({ type: 'failed', failure: 'unsupported' });
      return;
    }
    this.#signaling = new SignalingClient({
      url: signalingUrl(),
      roomId: this.#roomId,
      role: 'viewer',
      authentication: {
        type: 'auth:viewer',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
        roomId: this.#roomId,
        viewerSecret: this.#viewerSecret,
        displayName,
      },
      identity: (nonce) => this.#proveIdentity(nonce),
      needsViewerOffer: () => this.#peer?.needsOffer ?? true,
      onMessage: (message) => void this.#handleMessage(message),
      onDeadline: (reason) => this.#dispatch(reason === 'expired'
        ? { type: 'room-expired' }
        : { type: 'failed', failure: 'lost' }),
      onStateChange: (signaling) => {
        this.#diagnostics.record('signaling.state', { state: signaling });
        this.#dispatch({ type: 'signaling', state: signaling });
      },
    });
    this.#peer = new ViewerPeerConnection({
      sendSignal: (message) => this.#sendRequest(message),
      onStream: (stream) => this.#patch({ stream }),
      onMetrics: (metrics) => {
        this.#observe(metrics);
        this.#patch({ metrics });
      },
      onState: (connectionState, iceState) => {
        if (iceState === 'failed') this.#observe('failed');
        this.#recovery.update(connectionState);
        this.#diagnostics.record('connection.state', { connectionState, iceState });
        this.#dispatch({ type: 'connection', state: connectionState });
      },
      onMarker: (marker) => {
        const pointer = transitionPointer(this.#state.pointer, { kind: 'point', marker, now: performance.now() });
        if (pointer === this.#state.pointer) return;
        this.#patch({ pointer });
        setTimeout(() => {
          if (this.#state.pointer === pointer) {
            this.#patch({ pointer: transitionPointer(pointer, { kind: 'expire', marker }) });
          }
        }, 2000);
      },
      onChat: (message) => this.chat.addMessage(message.sender, message.text),
    });
    this.#signaling.connect();
  }

  /** Leaves the room (or tears down for unmount); a later `requestAccess` rejoins. */
  public disconnect(): void {
    this.#teardown(true);
    this.#dispatch({ type: 'leave' });
  }

  public receivedFrame(stream: MediaStream): void {
    if (this.#state.stream === stream) this.#peer?.signal({ kind: 'firstFrame' });
  }

  public setDataSaver(dataSaver: boolean): void {
    this.#patch({ dataSaver });
    this.#peer?.limitVideo(dataSaver);
  }

  public point(x: number, y: number): void {
    this.#peer?.signal({ kind: 'point', x: Math.round(x * 65535), y: Math.round(y * 65535) });
  }

  /**
   * Sends a chat line. Returns `false` when it cannot go out, so whoever typed
   * it keeps the text. Chat travels with the picture: while that connection is
   * down a line would only seem to be sent.
   */
  public sendChat(text: string): boolean {
    const trimmed = text.trim();
    const { phase } = this.#state;
    if (!trimmed || !fitsChat(trimmed)) return false;
    if (phase.kind !== 'admitted' || phase.media === 'recovering') return false;
    const sender = this.#state.displayName ?? GUEST_NAME;
    if (!this.#peer?.sendChat({ sender, text: trimmed })) return false;
    this.chat.addMessage(sender, trimmed, true);
    return true;
  }

  /** A user-initiated recovery attempt; bypasses the automatic rate limit. */
  public requestReconnect(): void {
    this.#recovery.requestNow();
  }

  /** `suggestion` is offered to a viewer who has no name here yet. */
  public openNameEditor(suggestion = ''): void {
    this.#editName({ type: 'open', current: this.#state.displayName ?? suggestion });
  }

  public changeNameDraft(draft: string): void {
    this.#editName({ type: 'change', draft });
  }

  public cancelNameEdit(): void {
    this.#editName({ type: 'cancel' });
  }

  public saveDisplayName(): void {
    const editor = this.#state.nameEditor;
    if (editor.kind !== 'editing') return;
    const requestId = crypto.randomUUID();
    this.#editName({ type: 'submit', requestId });
    try {
      this.#send({
        type: 'viewer:update-display-name',
        protocolVersion: PROTOCOL_VERSION,
        requestId,
        displayName: draftDisplayName(editor.draft),
      });
    } catch {
      this.#editName({ type: 'send-failed', error: NAME_SEND_FAILED });
    }
  }

  public diagnosticsJson(): string {
    return JSON.stringify(
      this.#diagnostics.export({
        protocolVersion: PROTOCOL_VERSION,
        signaling: this.#signaling?.state ?? 'closed',
        phase: describeViewerPhase(this.#state.phase),
        connectionState: this.#peer?.connectionState ?? 'closed',
        media: mediaSummary(this.#state.metrics),
        roomExpiresAt: this.#state.room?.expiresAt,
      }),
      null,
      2,
    );
  }

  async #handleMessage(message: ServerMessage): Promise<void> {
    // `ended` is final: nothing the server says afterwards changes it.
    if (this.#state.phase.kind === 'ended') return;
    switch (message.type) {
      case 'auth:succeeded': {
        const newPeer = this.#selfPeerId !== null && this.#selfPeerId !== message.peerId;
        if (newPeer) {
          // A fresh authentication replaced an expired resume: the old media
          // connection is orphaned, so drop it and await a fresh offer.
          this.#recovery.stop();
          this.#peer?.close();
          this.#patch({ stream: null, metrics: null });
          this.#diagnostics.record('session.reauthenticated');
        }
        this.#selfPeerId = message.peerId;
        this.#credentialRefresh.schedule(message.iceConfiguration.expiresAt, message.serverTimestamp);
        this.#peer?.configure(message.iceConfiguration);
        const self = findSelf(message.snapshot, message.peerId);
        const displayName = self?.displayName ?? null;
        this.#patch({ room: roomOf(message.snapshot, message.peerId), displayName });
        this.#dispatch({
          type: 'authenticated',
          approved: self?.viewerState === 'approved',
          presenterConnected: message.snapshot.presenterConnected,
          sharing: message.snapshot.sharingState,
          newPeer,
        });
        this.#editName({ type: 'authenticated', displayName });
        break;
      }
      case 'auth:identity-challenge':
        this.#diagnostics.record('auth.identity-challenge');
        break;
      case 'room:snapshot': {
        const self = this.#selfPeerId ? findSelf(message.snapshot, this.#selfPeerId) : undefined;
        this.#patch({
          room: roomOf(message.snapshot, this.#selfPeerId),
          ...(self ? { displayName: self.displayName ?? null } : {}),
        });
        this.#dispatch({ type: 'sharing', sharing: message.snapshot.sharingState });
        this.#dispatch({ type: 'presenter', online: message.snapshot.presenterConnected });
        break;
      }
      case 'room:sharing-state-updated': {
        const phase = this.#state.phase;
        if (
          (phase.kind === 'pending' || phase.kind === 'admitted') &&
          phase.sharing !== message.sharingState
        ) {
          this.chat.addSystem(sharingStateSystemLine(message.sharingState));
        }
        this.#dispatch({ type: 'sharing', sharing: message.sharingState });
        break;
      }
      case 'viewer:approved':
        if (message.peerId === this.#selfPeerId) this.#dispatch({ type: 'approved' });
        break;
      case 'viewer:rejected':
        if (message.peerId === this.#selfPeerId) {
          // The presenter's rejection names its request; the server timing a
          // pending request out names none.
          this.#dispatch({ type: 'rejected', expired: message.requestId === null });
        }
        break;
      case 'viewer:kicked':
        if (message.peerId === this.#selfPeerId) this.#dispatch({ type: 'kicked' });
        break;
      case 'viewer:display-name-updated':
        if (message.peerId === this.#selfPeerId) {
          this.#patch({ displayName: message.displayName ?? null });
          this.#editName({ type: 'saved', requestId: message.requestId });
        }
        break;
      case 'signal:offer':
        this.#presenterPeerId = message.sourcePeerId;
        this.#dispatch({ type: 'offer' });
        try {
          await this.#peer?.acceptOffer(message.sourcePeerId, message.sdp, message.iceRestart);
        } catch {
          this.#diagnostics.record('offer.failed');
        }
        break;
      case 'signal:ice-candidate':
        try {
          await this.#peer?.addRemoteCandidate({
            candidate: message.candidate,
            sdpMid: message.sdpMid,
            sdpMLineIndex: message.sdpMLineIndex,
          });
        } catch {
          this.#diagnostics.record('remote-candidate.failed');
        }
        break;
      case 'ice:configuration':
        this.#credentialRefresh.schedule(message.configuration.expiresAt, message.serverTimestamp);
        this.#peer?.configure(message.configuration);
        break;
      case 'presenter:disconnected':
        this.#dispatch({ type: 'presenter', online: false });
        break;
      case 'presenter:resumed':
        this.#dispatch({ type: 'presenter', online: true });
        break;
      case 'room:closed':
        this.#dispatch({ type: 'room-closed' });
        break;
      case 'room:expired':
        this.#dispatch({ type: 'room-expired' });
        break;
      case 'error':
        this.#handleError(message);
        break;
      case 'auth:failed':
        this.#dispatch({ type: 'failed', failure: message.code });
        break;
      case 'viewer:pending':
      case 'viewer:left':
      case 'viewer:resumed':
      case 'room:capacity-updated':
      case 'signal:answer':
      case 'signal:ice-restart':
        break;
    }
  }

  #handleError(message: Extract<ServerMessage, { type: 'error' }>): void {
    if (message.code === 'room_closed') {
      this.#dispatch({ type: 'room-closed' });
      return;
    }
    if (message.code === 'room_expired') {
      this.#dispatch({ type: 'room-expired' });
      return;
    }
    const editor = this.#state.nameEditor;
    if (editor.kind === 'saving' && message.requestId === editor.requestId) {
      this.#editName({ type: 'failed', requestId: editor.requestId, error: NAME_NOT_SAVED });
      return;
    }
    // Every other error answers one message this session sent, most often a
    // routed signal (an answer, a candidate, an ICE restart request) the
    // server could not deliver while the presenter is briefly disconnected,
    // or one sent while re-authenticating. Recovery retries and the
    // presenter's re-offer re-establishes media, so the session stays usable:
    // only an authentication rejection or the room ending is final.
    const tracked = message.requestId !== null && this.#sentRequestIds.delete(message.requestId);
    this.#diagnostics.record(tracked ? 'signal.rejected' : 'server.error', {
      code: message.code,
    });
  }

  async #proveIdentity(nonce: Uint8Array): Promise<{ publicKey: string; signature: string } | null> {
    const asked = this.#signaling;
    await identityStore.load();
    // The session this question belongs to may have been left meanwhile.
    if (this.#signaling !== asked) return null;
    const identity = identityStore.getSnapshot();
    this.#dispatch({ type: 'identity-asked', known: identity.status === 'ready' });
    if (identity.status !== 'ready') return null;
    const signature = await identityStore.sign(nonce);
    return { publicKey: identity.publicKeyBase64, signature: bytesToBase64(signature) };
  }

  #requestRecovery(): void {
    const phase = this.#state.phase;
    if (!this.#presenterPeerId || phase.kind !== 'admitted') return;
    if (this.#peer?.connectionState === 'closed') {
      // Nothing is left to restart. The server passes the wish for a new
      // offer on as soon as the presenter is there.
      this.#diagnostics.record('offer.requested');
      this.#signaling?.resumeNow();
      return;
    }
    if (phase.presenter === 'offline') {
      // The presenter cannot receive the signal; its resume re-offer recovers
      // media instead.
      return;
    }
    this.#diagnostics.record('ice.restart-requested');
    this.#sendRequest({
      type: 'signal:ice-restart',
      protocolVersion: PROTOCOL_VERSION,
      requestId: crypto.randomUUID(),
      destinationPeerId: this.#presenterPeerId,
    });
  }

  #requestIceRefresh(): void {
    this.#diagnostics.record('ice.refresh-requested');
    this.#sendRequest({
      type: 'ice:refresh',
      protocolVersion: PROTOCOL_VERSION,
      requestId: crypto.randomUUID(),
    });
  }

  /**
   * Sends a routed signal or refresh, remembering its id so an error reply is
   * attributed to it. While signaling is down the request is dropped: the
   * reconnect re-authenticates, which delivers fresh ICE configuration, and
   * the presenter's re-offer re-establishes media.
   */
  #sendRequest(message: ClientRequest): void {
    this.#sentRequestIds.add(message.requestId);
    if (this.#sentRequestIds.size > TRACKED_REQUEST_LIMIT) {
      const oldest = this.#sentRequestIds.values().next().value;
      if (oldest !== undefined) this.#sentRequestIds.delete(oldest);
    }
    try {
      this.#send(message);
    } catch {
      this.#sentRequestIds.delete(message.requestId);
      this.#diagnostics.record('signal.dropped', { type: message.type });
    }
  }

  #send(message: ClientMessage): void {
    if (!this.#signaling) throw new Error('Signaling is not connected.');
    this.#signaling.send(message);
  }

  #dispatch(event: ViewerEvent): void {
    const previous = this.#state.phase;
    const phase = viewerTransition(previous, event);
    if (phase === previous) return;
    if (phase.kind === 'admitted' && phase.sharing === 'live') this.#observe('live');
    if (phase.kind === 'ended' || phase.kind === 'idle') {
      if (phase.kind === 'ended' && phase.reason === 'failed') this.#observe('interrupted');
      this.#observe('end');
    }
    if (phase.kind === 'ended') {
      this.#patch({ phase, stream: null, metrics: null });
      // The server already removed this viewer (or never admitted it), so
      // there is nobody to tell it is leaving.
      this.#teardown(false);
    } else {
      this.#patch({ phase });
    }
  }

  #editName(event: NameEditorEvent): void {
    const nameEditor = nameEditorTransition(this.#state.nameEditor, event);
    if (nameEditor !== this.#state.nameEditor) this.#patch({ nameEditor });
  }

  #teardown(sendLeave: boolean): void {
    this.#recovery.stop();
    this.#credentialRefresh.stop();
    this.#peer?.close();
    this.#peer = null;
    const signaling = this.#signaling;
    this.#signaling = null;
    signaling?.disconnect(sendLeave);
  }

  #patch(patch: Partial<ViewerSessionState>): void {
    const next = { ...this.#state, ...patch };
    if (next.stream !== this.#state.stream || next.phase.kind !== 'admitted' || next.phase.sharing !== 'live') {
      next.pointer = { kind: 'enabled' };
    }
    this.#state = next;
    this.#listeners.forEach((listener) => listener());
  }
}

function findSelf(snapshot: RoomSnapshot, peerId: string) {
  return [...snapshot.pendingViewers, ...snapshot.approvedViewers].find(
    (viewer) => viewer.peerId === peerId,
  );
}

function roomOf(snapshot: RoomSnapshot, selfPeerId: string | null): ViewerRoom {
  return {
    expiresAt: snapshot.expiresAt,
    othersWatching: snapshot.approvedViewers.filter((viewer) => viewer.peerId !== selfPeerId).length,
  };
}
