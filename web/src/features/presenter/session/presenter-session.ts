import type {
  ClientMessage,
  ErrorCode,
  IceConfiguration,
  RoomSnapshot,
  ServerMessage,
  SharingState,
} from '@/generated/protocol';
import { PROTOCOL_VERSION, signalingUrl } from '@/config/environment';
import { CHAT_MAX_SENDER_CHARACTERS, fitsChat } from '@/lib/chat/chat-channel';
import { ChatLog, sharingStateSystemLine } from '@/lib/chat/chat-log';
import { DiagnosticsCollector, mediaSummary } from '@/lib/diagnostics/diagnostics-collector';
import {
  SignalingClient,
  type SignalingState,
} from '@/lib/signaling/signaling-client';
import { leftRooms } from '@/lib/rooms/left-rooms';
import { loadAppSettings } from '@/lib/settings/app-settings';
import { clearPresenterCredentials } from '@/lib/storage/session-storage';
import { IceRefreshScheduler } from '@/lib/webrtc/ice-refresh-scheduler';
import { CodecCapabilityService, type CodecMode } from '@/lib/webrtc/codec-capability-service';
import type { CaptureMode, QualityStrategy } from '@/lib/webrtc/profiles';
import type { ExternalStateStore } from '@/hooks/use-session-state';
import { captureProblem } from '@/lib/media/capture-problem';
import { ScreenCaptureManager } from '../media/screen-capture-manager';
import type { CaptureResolution } from '@/lib/media/capture-resolution';
import {
  PresenterConnectionManager,
  type PresenterPeerStatus,
} from '../webrtc/presenter-connection-manager';
import {
  captureOperation,
  initialCaptureState,
  transition,
  type Capture,
  type CaptureEvent,
  type EndReason,
  type SharingSync,
} from './capture-machine';
import {
  connectionTransition,
  type PresenterConnection,
  type PresenterConnectionEvent,
  type RejectionReason,
} from './connection-machine';
import {
  hasPendingAction,
  initialNoticeState,
  noticeTransition,
  type NoticeEvent,
  type NoticeState,
  type ViewerAction,
} from './notice-machine';
import { withPendingViewer, withResumedViewer } from './presenter-snapshot';
import {
  LIMIT_SETTLED,
  viewerLimitTransition,
  type ViewerLimitChange,
  type ViewerLimitEvent,
} from './viewer-limit-machine';

import { transitionPointer, type PointerState } from '@/lib/webrtc/pointer-machine';

/** Who you are to the others while you have given no name. */
export const PRESENTER_NAME = 'Presenter';

export interface PresenterSessionState {
  pointer: PointerState;
  /** The first viewer to see the picture, for a moment after that. */
  receipt: { kind: 'waiting' } | { kind: 'received'; peerId: string; name: string } | { kind: 'dismissed' };
  signaling: SignalingState;
  /** The room connection as the controls see it; see `connection-machine`. */
  connection: PresenterConnection;
  snapshot: RoomSnapshot | null;
  /** The local capture; see `capture-machine`. `ended` means the room ended. */
  capture: Capture;
  /** The server's sharing state, converging on the one `capture` implies. */
  sharing: SharingSync;
  captureMode: CaptureMode;
  captureResolution: CaptureResolution;
  qualityStrategy: QualityStrategy;
  codecMode: CodecMode;
  audioRequested: boolean;
  viewerUrl: string;
  peerStatuses: Readonly<Record<string, PresenterPeerStatus>>;
  displayName: string;
  /** Viewer actions awaiting the server, and the notice above the stage; see `notice-machine`. */
  notices: NoticeState;
  /** A change to the viewer limit on its way; see `viewer-limit-machine`. */
  viewerLimit: ViewerLimitChange;
}

export class PresenterSession implements ExternalStateStore<PresenterSessionState> {
  public readonly chat = new ChatLog();
  readonly #listeners = new Set<() => void>();
  readonly #diagnostics = new DiagnosticsCollector();
  readonly #signaling: SignalingClient;
  readonly #connections: PresenterConnectionManager;
  readonly #capture: ScreenCaptureManager;
  readonly #roomId: string;
  readonly #credentialRefresh = new IceRefreshScheduler({
    requestRefresh: () => this.#requestIceRefresh(),
  });
  #iceConfiguration: IceConfiguration | null = null;
  /** How long the server waits for a presenter who went away, and when the room ends anyway. */
  #stay = { grace: 0, end: 0 };
  #unwatch: (() => void) | undefined;
  /** Source of capture operation ids; see `Capture`. */
  #operation = 0;
  #state: PresenterSessionState;

  public constructor(
    roomId: string,
    presenterSecret: string,
    viewerUrl: string,
    displayName = PRESENTER_NAME,
    initialPreferences: {
      captureMode?: CaptureMode;
      captureResolution?: CaptureResolution;
      audioRequested?: boolean;
    } = {},
  ) {
    const defaults = loadAppSettings();
    this.#roomId = roomId;
    this.#state = {
      pointer: { kind: 'enabled' },
      receipt: { kind: 'waiting' },
      signaling: 'idle',
      connection: { kind: 'connecting' },
      snapshot: null,
      ...initialCaptureState,
      captureMode: initialPreferences.captureMode ?? defaults.captureMode,
      captureResolution:
        initialPreferences.captureResolution ?? defaults.captureResolution,
      qualityStrategy: defaults.qualityStrategy,
      codecMode: new CodecCapabilityService().supportedModes().includes(defaults.codecMode)
        ? defaults.codecMode : 'auto',
      audioRequested: initialPreferences.audioRequested ?? defaults.captureAudio,
      viewerUrl,
      peerStatuses: {},
      displayName,
      notices: initialNoticeState,
      viewerLimit: LIMIT_SETTLED,
    };
    this.#signaling = new SignalingClient({
      url: signalingUrl(),
      roomId,
      role: 'presenter',
      authentication: {
        type: 'auth:presenter',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
        roomId,
        presenterSecret,
      },
      onMessage: (message) => void this.#handleMessage(message),
      onDeadline: (reason) => {
        if (reason === 'expired') this.#endLocally('expired');
        else this.#rejectSession('lost');
      },
      onStateChange: (signaling) => {
        this.#patch({ signaling });
        this.#dispatchConnection({ type: 'SIGNALING', state: signaling, now: Date.now() });
        this.#diagnostics.record('signaling.state', { state: signaling });
      },
    });
    this.#connections = new PresenterConnectionManager({
      sendSignal: (message) => this.#signaling.send(message),
      onStatus: (status) => {
        this.#patch({
          peerStatuses: { ...this.#state.peerStatuses, [status.peerId]: status },
        });
      },
      onStage: ({ peerId, name }, signal) => {
        if (this.#state.capture.kind !== 'live') return;
        if (signal.kind === 'firstFrame' && this.#state.receipt.kind === 'waiting') {
          const receipt = { kind: 'received', peerId, name } as const;
          this.#patch({ receipt });
          setTimeout(() => {
            if (this.#state.receipt === receipt) this.#patch({ receipt: { kind: 'dismissed' } });
          }, 4000);
        }
        if (signal.kind !== 'point') return;
        const marker = { kind: 'marker', name, x: signal.x, y: signal.y } as const;
        const pointer = transitionPointer(this.#state.pointer, { kind: 'point', marker, now: performance.now() });
        if (pointer.kind !== 'visible' || pointer.marker !== marker) return;
        this.#patch({ pointer });
        this.#connections.sendMarker(marker);
        setTimeout(() => {
          if (this.#state.pointer === pointer) {
            this.#patch({ pointer: transitionPointer(pointer, { kind: 'expire', marker }) });
          }
        }, 2000);
      },
      onChat: (_peerId, message) => this.chat.addMessage(message.sender, message.text),
      diagnostics: this.#diagnostics,
    });
    this.#capture = new ScreenCaptureManager(
      () => this.#onCaptureEnded(),
      (stream) => this.#dispatchCapture({ type: 'SOUND_ENDED', stream }),
    );
  }

  public getSnapshot = (): PresenterSessionState => this.#state;

  public subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  public connect(): void {
    this.#unwatch ??= leftRooms.subscribe(() => {
      // The server lets go of this page without a word when it lets in another one.
      const { kind } = this.#state.connection;
      const inside = kind === 'connected' || kind === 'reconnecting';
      if (inside && leftRooms.runsElsewhere(this.#roomId)) this.#rejectSession('replaced');
    });
    this.#signaling.connect();
  }

  public async setPreferences(preferences: {
    captureMode?: CaptureMode;
    captureResolution?: CaptureResolution;
    qualityStrategy?: QualityStrategy;
    codecMode?: CodecMode;
    audioRequested?: boolean;
  }): Promise<void> {
    this.#patch(preferences);
    if (preferences.audioRequested !== undefined) this.#capture.shareSound(preferences.audioRequested);
    if (this.#iceConfiguration) {
      await this.#connections.configure(
        this.#iceConfiguration,
        preferences.captureMode ?? this.#state.captureMode,
        preferences.qualityStrategy ?? this.#state.qualityStrategy,
        preferences.codecMode ?? this.#state.codecMode,
      );
    }
  }

  /** Starts sharing from idle, or resumes it from paused. */
  public async startSharing(): Promise<void> {
    const op = this.#nextOperation();
    if (!this.#dispatchCapture({ type: 'START', op })) return;
    const resuming = this.#state.capture.kind === 'acquiring' && this.#state.capture.from.kind === 'paused';
    this.#dispatchNotice({ type: 'CAPTURE_SETTLED' });
    try {
      const result = await this.#capture.start(
        this.#state.captureMode,
        this.#state.audioRequested,
        this.#state.captureResolution,
      );
      if (!this.#isCurrentOperation(op)) {
        this.#capture.stop();
        return;
      }
      if (!this.#iceConfiguration) throw new Error('Signaling authentication is not complete.');
      await this.#connections.configure(
        this.#iceConfiguration,
        this.#state.captureMode,
        this.#state.qualityStrategy,
        this.#state.codecMode,
      );
      if (!this.#isCurrentOperation(op)) {
        this.#capture.stop();
        return;
      }
      const failures = await this.#connections.setSource(result.stream);
      if (!this.#isCurrentOperation(op)) {
        this.#capture.stop();
        return;
      }
      if (failures.length > 0) {
        throw new Error(`Could not start sharing for ${failures.length} viewer connection(s).`);
      }
      // The browser can end capture while configure or setSource is pending.
      // Roll back the senders before allowing another acquisition.
      if (result.stream.getVideoTracks()[0]?.readyState !== 'live') {
        throw new Error('Screen sharing ended before it could start.');
      }
      // Live locally now; the sync tells the server, or queues it while
      // signaling is down.
      this.#dispatchCapture({
        type: 'PICKED',
        op,
        stream: result.stream,
        settings: result.settings,
      });
      this.#diagnostics.record(resuming ? 'capture.resumed' : 'capture.started', result.settings);
    } catch (error) {
      this.#capture.stop();
      if (!this.#isCurrentOperation(op)) return;
      // No sender may keep the source that was just released.
      await this.#connections.pauseSource();
      if (!this.#dispatchCapture({ type: 'FAILED', op })) return;
      this.#reportCapture(error, false);
    }
  }

  /** Leaves a notice about a capture that failed, unless the presenter only closed the picker. */
  #reportCapture(error: unknown, changing: boolean): void {
    const problem = captureProblem(error);
    if (!problem) return;
    this.#diagnostics.record('capture.failed', { problem });
    this.#dispatchNotice({ type: 'CAPTURE_FAILED', problem, changing });
  }

  /** Pauses sharing: the capture is released and viewers see the paused slate. */
  public async pauseSharing(): Promise<void> {
    const op = this.#nextOperation();
    if (!this.#dispatchCapture({ type: 'PAUSE', op })) return;
    await this.#releaseCapture(op);
  }

  /**
   * Stops sharing and returns the room to idle. Peer connections and chat
   * stay alive; only the capture is released and senders go silent.
   */
  public async stopSharing(): Promise<void> {
    const op = this.#nextOperation();
    const fromPaused = this.#state.capture.kind === 'paused';
    if (!this.#dispatchCapture({ type: 'STOP', op })) return;
    if (fromPaused) {
      // Paused sharing holds no capture, so idling is just a state change.
      this.#dispatchNotice({ type: 'CAPTURE_SETTLED' });
      this.#diagnostics.record('capture.stopped', { fromPaused: true });
      return;
    }
    await this.#releaseCapture(op);
  }

  /** The browser's own "Stop sharing" ended the capture: treated as a pause. */
  #onCaptureEnded(): void {
    const op = this.#nextOperation();
    if (this.#dispatchCapture({ type: 'TRACK_ENDED', op })) void this.#releaseCapture(op);
  }

  /**
   * Completes a suspend. The capture stops and the senders go silent whether
   * or not signaling is up; the server learns of it through the sync.
   */
  async #releaseCapture(op: number): Promise<void> {
    const capture = this.#state.capture;
    if (capture.kind !== 'suspending' || capture.op !== op) return;
    const paused = capture.target.kind === 'paused';
    this.#capture.stop();
    const failures = await this.#connections.pauseSource();
    if (!this.#isCurrentOperation(op)) return;
    this.#dispatchCapture({ type: 'SUSPENDED', op });
    this.#dispatchNotice({ type: 'CAPTURE_SETTLED' });
    this.#diagnostics.record(paused ? 'capture.paused' : 'capture.stopped', {
      replacementFailures: failures.length,
    });
  }

  public async changeSource(): Promise<void> {
    const op = this.#nextOperation();
    if (!this.#dispatchCapture({ type: 'CHANGE_SOURCE', op })) return;
    this.#dispatchNotice({ type: 'CAPTURE_SETTLED' });
    try {
      const result = await this.#capture.changeSource(
        this.#state.captureMode,
        this.#state.audioRequested,
        this.#state.captureResolution,
        (stream, signal) => {
          if (!this.#isCurrentOperation(op)) throw new CaptureSupersededError();
          return this.#connections.replaceSource(stream, signal);
        },
      );
      if (!this.#isCurrentOperation(op)) {
        result.stream.getTracks().forEach((track) => track.stop());
        if (this.#state.capture.kind !== 'live') this.#capture.stop();
        return;
      }
      this.#dispatchCapture({
        type: 'SOURCE_CHANGED',
        op,
        stream: result.stream,
        settings: result.settings,
      });
      this.#diagnostics.record('capture.changed', result.settings);
    } catch (error) {
      if (!this.#isCurrentOperation(op)) return;
      this.#dispatchCapture({ type: 'SOURCE_CHANGE_FAILED', op });
      this.#reportCapture(error, true);
    }
  }

  public togglePointers(): void {
    this.#patch({ pointer: transitionPointer(this.#state.pointer, { kind: 'toggle' }) });
  }

  /** Sends a chat line. Returns `false` when it cannot go out, so whoever typed it keeps the text. */
  public sendChat(text: string): boolean {
    const trimmed = text.trim();
    if (!trimmed || !fitsChat(trimmed) || this.#state.capture.kind === 'ended') return false;
    this.chat.addMessage(this.#state.displayName, trimmed, true);
    this.#connections.sendChat({ sender: this.#state.displayName, text: trimmed });
    return true;
  }

  public setDisplayName(displayName: string): void {
    // Chat refuses a longer sender. An identity may have one from before names were limited.
    const name = [...displayName.trim()].slice(0, CHAT_MAX_SENDER_CHARACTERS).join('');
    if (name) this.#patch({ displayName: name });
  }

  public approveViewer(peerId: string): void {
    this.#sendViewerAction({ kind: 'approve', peerId });
  }

  public rejectViewer(peerId: string): void {
    this.#sendViewerAction({ kind: 'reject', peerId });
  }

  public kickViewer(peerId: string): void {
    if (this.#sendViewerAction({ kind: 'kick', peerId })) this.#connections.removeViewer(peerId);
  }

  /** Changes how many people may watch at once. People already in the room stay. */
  public setViewerLimit(maximumViewers: number): void {
    const requestId = crypto.randomUUID();
    try {
      this.#send({
        type: 'room:update-capacity',
        protocolVersion: PROTOCOL_VERSION,
        requestId,
        maximumViewers,
      });
    } catch {
      this.#dispatchViewerLimit({ type: 'UNSENT' });
      return;
    }
    this.#dispatchViewerLimit({ type: 'SENT', requestId, limit: maximumViewers });
  }

  public dismissNotice(): void {
    this.#dispatchNotice({ type: 'DISMISSED' });
  }

  public async restartViewerIce(peerId: string): Promise<void> {
    await this.#connections.restartIce(peerId, 'manual');
  }

  public endRoom(): void {
    if (this.#state.capture.kind === 'ended') return;
    this.#endLocally('closed');
    try {
      this.#send({
        type: 'room:close',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
      });
    } catch {
      // Local media cleanup is authoritative even if signaling is already gone.
    }
    this.#signaling.disconnect(false);
  }

  /**
   * Leaves without closing the room; only Close room (`endRoom`) ends it.
   * The server keeps the room open for the presenter's resume grace window:
   * viewers keep their server state and see the presenter as disconnected,
   * the stored presenter credentials rejoin from any tab, and the resume
   * token resumes from this one. The server closes the room if nobody
   * returns within the window. Until then Home leads back; see `leftRooms`.
   */
  public leave(): void {
    this.disconnect();
  }

  /** How many milliseconds the server keeps the room without this page. */
  public staysWithoutYou(): number {
    const { connection } = this.#state;
    const since = connection.kind === 'reconnecting' ? connection.since : Date.now();
    return Math.min(since + this.#stay.grace, this.#stay.end) - Date.now();
  }

  /** Leaves a way back into the room for that long. */
  public rememberWayBack(): void {
    leftRooms.leave(this.#roomId, Date.now() + this.staysWithoutYou());
  }

  /**
   * Releases the capture and every peer connection, tells the room sharing
   * stopped if signaling is still up (otherwise the next authentication
   * reconciles it), and drops the socket. It never sends `peer:leave`, which
   * the server treats as closing the room for a presenter; unmounting the
   * workspace therefore leaves the room open just like Leave.
   */
  public disconnect(): void {
    this.rememberWayBack();
    this.#release();
  }

  #release(): void {
    this.#unwatch?.();
    this.#unwatch = undefined;
    this.#credentialRefresh.stop();
    this.#dispatchCapture({ type: 'RELEASED' });
    this.#capture.stop();
    this.#connections.stopAll();
    this.#signaling.disconnect(false);
  }

  public diagnosticsJson(): string {
    const { capture } = this.#state;
    return JSON.stringify(
      this.#diagnostics.export({
        protocolVersion: PROTOCOL_VERSION,
        signaling: this.#state.signaling,
        capture: capture.kind,
        sharing: this.#state.sharing,
        captureSettings: capture.kind === 'live' ? capture.settings : null,
        peers: Object.values(this.#state.peerStatuses).map((peer) => ({
          connection: peer.connectionState,
          profile: peer.profile.id,
          media: mediaSummary(peer.metrics),
        })),
        roomExpiresAt: this.#state.snapshot?.expiresAt,
        peerCount: Object.keys(this.#state.peerStatuses).length,
      }),
      null,
      2,
    );
  }

  async #handleMessage(message: ServerMessage): Promise<void> {
    switch (message.type) {
      case 'auth:succeeded': {
        this.#stay = {
          grace: Date.parse(message.resumeExpiresAt) - Date.parse(message.serverTimestamp),
          end: Date.now() + message.snapshot.expiresInSeconds * 1_000,
        };
        leftRooms.enter(this.#roomId, this.#stay.end);
        // Every authentication re-announces this capture's state. A reload, a
        // Leave and rejoin, or a fresh authentication (which resets the room
        // to idle) can leave the server at odds with it; the sync corrects
        // the server, never the capture.
        this.#dispatchCapture({
          type: 'AUTH_SUCCEEDED',
          sharingState: message.snapshot.sharingState,
        });
        this.#dispatchNotice({ type: 'AUTH_SUCCEEDED' });
        this.#dispatchViewerLimit({ type: 'AUTH_SUCCEEDED' });
        this.#iceConfiguration = message.iceConfiguration;
        this.#credentialRefresh.schedule(message.iceConfiguration.expiresAt, message.serverTimestamp);
        await this.#connections.configure(
          message.iceConfiguration,
          this.#state.captureMode,
          this.#state.qualityStrategy,
          this.#state.codecMode,
        );
        await this.#applySnapshot(message.snapshot);
        await this.#connections.resumeRecovery();
        break;
      }
      case 'room:snapshot':
        this.#dispatchCapture({ type: 'SERVER_STATE', sharingState: message.snapshot.sharingState });
        await this.#applySnapshot(message.snapshot);
        break;
      case 'room:capacity-updated':
        if (this.#state.snapshot) {
          this.#patch({
            snapshot: { ...this.#state.snapshot, maximumViewers: message.maximumViewers },
          });
        }
        this.#dispatchViewerLimit({ type: 'ACKNOWLEDGED', requestId: message.requestId });
        break;
      case 'room:sharing-state-updated':
        if (this.#state.sharing.confirmed !== message.sharingState) {
          this.chat.addSystem(sharingStateSystemLine(message.sharingState));
        }
        this.#dispatchCapture({ type: 'SERVER_STATE', sharingState: message.sharingState });
        if (this.#state.snapshot) {
          this.#patch({
            snapshot: { ...this.#state.snapshot, sharingState: message.sharingState },
          });
        }
        break;
      case 'viewer:left':
      case 'viewer:kicked':
        this.#connections.removeViewer(message.peerId);
        this.#removePeerStatus(message.peerId);
        break;
      case 'viewer:pending':
        if (this.#state.snapshot) {
          this.#patch({ snapshot: withPendingViewer(this.#state.snapshot, message.viewer) });
        }
        break;
      case 'viewer:resumed':
        if (message.needsOffer) await this.#connections.replaceViewerConnection(message.peerId);
        if (this.#state.snapshot) {
          this.#patch({ snapshot: withResumedViewer(this.#state.snapshot, message.peerId) });
        }
        break;
      case 'viewer:display-name-updated':
        this.#connections.setViewerDisplayName(message.peerId, message.displayName);
        break;
      case 'signal:answer':
        await this.#connections.applyAnswer(message.sourcePeerId, message.sdp);
        break;
      case 'signal:ice-candidate':
        await this.#connections.addRemoteCandidate(message.sourcePeerId, {
          candidate: message.candidate,
          sdpMid: message.sdpMid,
          sdpMLineIndex: message.sdpMLineIndex,
        });
        break;
      case 'signal:ice-restart':
        await this.#connections.restartIce(message.sourcePeerId, 'viewer');
        break;
      case 'ice:configuration':
        this.#iceConfiguration = message.configuration;
        this.#credentialRefresh.schedule(message.configuration.expiresAt, message.serverTimestamp);
        await this.#connections.configure(
          message.configuration,
          this.#state.captureMode,
          this.#state.qualityStrategy,
          this.#state.codecMode,
        );
        break;
      case 'room:closed':
        this.#endRemotely('closed');
        break;
      case 'room:expired':
        this.#endRemotely('expired');
        break;
      case 'error':
        this.#handleError(message);
        break;
      case 'auth:failed': {
        const over = endReason(message.code);
        if (over) this.#endRemotely(over);
        else this.#rejectSession(message.code);
        break;
      }
      case 'viewer:approved':
      case 'viewer:rejected':
      case 'presenter:disconnected':
      case 'presenter:resumed':
      case 'signal:offer':
        break;
    }
  }

  /**
   * Server errors are matched to the presenter's own requests by id. Errors
   * for routed signals, credential refreshes and sharing-state syncs are left
   * to recovery and the next authentication, so they never reach the stage.
   */
  #handleError(message: Extract<ServerMessage, { type: 'error' }>): void {
    const { requestId, code } = message;
    const over = endReason(code);
    if (over) {
      this.#endRemotely(over);
      return;
    }
    if (requestId && this.#state.notices.pending[requestId]) {
      this.#dispatchNotice({ type: 'FAILED', requestId, code, snapshot: this.#state.snapshot });
      return;
    }
    const limit = this.#state.viewerLimit;
    if (requestId && limit.kind === 'sending' && limit.requestId === requestId) {
      this.#dispatchViewerLimit({ type: 'FAILED', requestId, reason: code });
      return;
    }
    this.#diagnostics.record('signal.rejected', { code });
  }

  async #applySnapshot(snapshot: RoomSnapshot): Promise<void> {
    if (this.#state.signaling !== 'connected') return;
    this.#patch({ snapshot });
    this.#dispatchNotice({ type: 'SNAPSHOT', snapshot });
    const approved = new Set(snapshot.approvedViewers.map((viewer) => viewer.peerId));
    for (const viewer of snapshot.approvedViewers) {
      if (this.#state.signaling !== 'connected') return;
      this.#connections.setViewerDisplayName(viewer.peerId, viewer.displayName ?? null);
      await this.#connections.addApprovedViewer(viewer.peerId);
    }
    for (const status of this.#connections.statuses) {
      if (!approved.has(status.peerId)) {
        this.#connections.removeViewer(status.peerId);
        this.#removePeerStatus(status.peerId);
      }
    }
  }

  #rejectSession(reason: RejectionReason): void {
    this.#release();
    this.#dispatchConnection({ type: 'REJECTED', reason });
    if (reason !== 'replaced') leftRooms.forget(this.#roomId);
  }

  /** The server says the room is over. */
  #endRemotely(reason: EndReason): void {
    this.#endLocally(reason);
    this.#signaling.disconnect(false);
  }

  /** Room closed or expired: everything local stops for good. */
  #endLocally(reason: EndReason): void {
    this.#dispatchCapture({ type: 'ROOM_ENDED', reason });
    this.#credentialRefresh.stop();
    this.#capture.stop();
    this.#connections.stopAll();
    clearPresenterCredentials(this.#roomId);
    leftRooms.forget(this.#roomId);
  }

  /** Sends one viewer action; `false` when it is a duplicate or could not be sent. */
  #sendViewerAction(action: ViewerAction): boolean {
    if (hasPendingAction(this.#state.notices, action.peerId)) return false;
    const requestId = crypto.randomUUID();
    try {
      this.#send(viewerActionMessage(action, requestId));
    } catch {
      this.#dispatchNotice({ type: 'UNSENT', requestId, action });
      return false;
    }
    this.#dispatchNotice({ type: 'SENT', requestId, action });
    return true;
  }

  #send(message: ClientMessage): void {
    this.#signaling.send(message);
  }

  #removePeerStatus(peerId: string): void {
    const next = { ...this.#state.peerStatuses };
    delete next[peerId];
    this.#patch({ peerStatuses: next });
  }

  #requestIceRefresh(): void {
    this.#diagnostics.record('ice.refresh-requested');
    try {
      this.#send({
        type: 'ice:refresh',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
      });
    } catch {
      // Signaling is down; re-authentication delivers a fresh configuration.
    }
  }

  #nextOperation(): number {
    this.#operation += 1;
    return this.#operation;
  }

  #isCurrentOperation(op: number): boolean {
    return captureOperation(this.#state.capture) === op;
  }

  /** Applies a capture event; `true` when the capture itself changed. */
  #dispatchCapture(event: CaptureEvent): boolean {
    const { capture, sharing } = this.#state;
    const next = transition({ capture, sharing }, event);
    const accepted = next.state.capture !== capture;
    if (accepted || next.state.sharing !== sharing) {
      const capture = next.state.capture;
      const pointer = capture.kind === 'live' && this.#state.capture.kind === 'live' &&
        capture.stream === this.#state.capture.stream ? this.#state.pointer :
        transitionPointer(this.#state.pointer, { kind: 'clear' });
      this.#patch({ capture, pointer, sharing: next.state.sharing });
    }
    if (next.send) this.#sendSharingState(next.send);
    return accepted;
  }

  #sendSharingState(sharingState: SharingState): void {
    try {
      this.#send({
        type: 'room:update-sharing-state',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
        sharingState,
      });
    } catch {
      // Signaling is down. The state stays desired in the sync and is sent
      // again on the next authentication.
    }
  }

  #dispatchNotice(event: NoticeEvent): void {
    const notices = noticeTransition(this.#state.notices, event);
    if (notices !== this.#state.notices) this.#patch({ notices });
  }

  #dispatchViewerLimit(event: ViewerLimitEvent): void {
    const viewerLimit = viewerLimitTransition(this.#state.viewerLimit, event);
    if (viewerLimit !== this.#state.viewerLimit) this.#patch({ viewerLimit });
  }

  #dispatchConnection(event: PresenterConnectionEvent): void {
    const connection = connectionTransition(this.#state.connection, event);
    if (connection !== this.#state.connection) this.#patch({ connection });
  }

  #patch(patch: Partial<PresenterSessionState>): void {
    this.#state = { ...this.#state, ...patch };
    this.#listeners.forEach((listener) => listener());
  }
}

/** The capture operation was overtaken by a stop, pause, or room end. */
class CaptureSupersededError extends Error {
  public constructor() {
    super('The capture operation was superseded.');
  }
}

/** What the server's code says about the end of the room, or `null` while it is open. */
function endReason(code: ErrorCode): EndReason | null {
  if (code === 'room_expired') return 'expired';
  return code === 'room_closed' ? 'closed' : null;
}

function viewerActionMessage(action: ViewerAction, requestId: string): ClientMessage {
  const base = { protocolVersion: PROTOCOL_VERSION, requestId, peerId: action.peerId };
  switch (action.kind) {
    case 'approve':
      return { type: 'viewer:approve', ...base };
    case 'reject':
      return { type: 'viewer:reject', ...base };
    case 'kick':
      return { type: 'viewer:kick', ...base };
  }
}
