import type { ClientMessage, PeerRole, ServerMessage } from '@/generated/protocol';
import { PROTOCOL_VERSION } from '@/config/environment';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { parseServerMessage } from '@/lib/protocol/validate-message';
import { browserStorage, type BrowserStorage } from '@/lib/storage/browser-storage';
import { storageKeys } from '@/lib/storage/session-storage';
import { advanceWatch, checkWatch, type LinkWatch } from './link-watch-machine';
import { advanceDeadline, beginSession, nextCheck, type DeadlineEvent, type DeadlineReason, type SessionDeadline } from './session-deadline-machine';

function sampleClock() {
  return { wall: Date.now(), monotonic: performance.now() };
}

/**
 * The signaling socket's lifecycle.
 *
 *   idle ──connect()──▶ connecting ──open──▶ authenticating ──auth:succeeded──▶ connected
 *   connecting | authenticating | connected ──socket closed or protocol error──▶ reconnecting
 *   connected ──resumeNow()──▶ reconnecting (new socket at once)
 *   reconnecting ──backoff elapsed──▶ reconnecting (new socket) ──open──▶ authenticating
 *   authenticating ──resume rejected──▶ reconnecting (fresh authentication next)
 *   authenticating ──auth:failed (fresh authentication)──▶ failed
 *   any ──disconnect()──▶ closed
 *
 * Terminal: `closed` and `failed`; only `connect()` leaves them. `failed`
 * always means the server definitively rejected the authentication; every
 * recoverable problem (a dropped socket, an unparseable frame) is
 * `reconnecting`. Healthy media is never touched by these transitions.
 */
export type SignalingState =
  | 'idle'
  | 'connecting'
  | 'authenticating'
  | 'connected'
  | 'reconnecting'
  | 'closed'
  | 'failed';

/**
 * Signs a friends-only identity challenge. The bytes are the domain-separated
 * challenge payload (see `identityChallengePayload`), not the raw nonce.
 * Resolves `null` when no identity is available, in which case the challenge
 * goes unanswered and the server fails the authentication.
 */
export type SignalingIdentityProvider = (
  payload: Uint8Array,
) => Promise<{ publicKey: string; signature: string } | null>;

interface SignalingClientOptions {
  url: string;
  roomId: string;
  role: PeerRole;
  authentication: ClientMessage;
  onMessage: (message: ServerMessage) => void;
  onStateChange: (state: SignalingState) => void;
  onDeadline: (reason: DeadlineReason) => void;
  identity?: SignalingIdentityProvider;
  needsViewerOffer?: () => boolean;
  storage?: BrowserStorage;
  webSocketFactory?: (url: string) => WebSocket;
}

export class SignalingClient {
  readonly #options: SignalingClientOptions;
  readonly #storage: BrowserStorage;
  readonly #webSocketFactory: (url: string) => WebSocket;
  #socket: WebSocket | null = null;
  #stopped = true;
  #attempt = 0;
  #reconnectTimer: number | null = null;
  #state: SignalingState = 'idle';
  #deadline: SessionDeadline | null = null;
  #deadlineTimer: number | undefined;
  #watch: LinkWatch = { kind: 'authenticating' };

  public constructor(options: SignalingClientOptions) {
    this.#options = options;
    this.#storage = options.storage ?? browserStorage('sessionStorage');
    this.#webSocketFactory = options.webSocketFactory ?? ((url) => new WebSocket(url));
  }

  public get state(): SignalingState {
    return this.#state;
  }

  public connect(): void {
    if (!this.#stopped) return;
    this.#stopped = false;
    this.#deadline = beginSession(sampleClock());
    window.addEventListener('pageshow', this.#checkDeadline);
    window.addEventListener('focus', this.#checkDeadline);
    document.addEventListener('visibilitychange', this.#checkDeadline);
    this.#checkDeadline();
    this.#open(false);
  }

  readonly #checkDeadline = (): void => {
    if (!this.#advance({ type: 'check' }) || !this.#socket) return;
    const socket = this.#socket;
    const now = sampleClock();
    switch (checkWatch(this.#watch, now)) {
      case 'wait': return;
      case 'lost': this.#dropSilentSocket(socket); return;
      case 'probe': {
        const requestId = crypto.randomUUID();
        this.#watch = advanceWatch(this.#watch, now, { type: 'probe', requestId });
        try {
          this.send({ type: 'ice:refresh', protocolVersion: PROTOCOL_VERSION, requestId });
        } catch {
          this.#dropSilentSocket(socket);
        }
      }
    }
  };

  #dropSilentSocket(socket: WebSocket): void {
    if (socket !== this.#socket) return;
    this.#socket = null;
    socket.close(4003, 'signaling timeout');
    if (!this.#stopped) this.#scheduleReconnect();
  }

  #advance(event: DeadlineEvent): boolean {
    if (!this.#deadline) return false;
    const now = sampleClock();
    const state = advanceDeadline(this.#deadline, event, now);
    this.#deadline = state;
    window.clearTimeout(this.#deadlineTimer);
    if (state.kind === 'ended') {
      this.disconnect(false);
      this.#options.onDeadline(state.reason);
      return false;
    }
    // Periodically re-read wall time across OS suspend even without focus.
    this.#deadlineTimer = window.setTimeout(() => {
      if (state === this.#deadline) this.#checkDeadline();
    }, Math.min(1000, nextCheck(state, now)));
    return true;
  }

  #stopDeadline(): void {
    window.clearTimeout(this.#deadlineTimer);
    this.#deadline = null;
    window.removeEventListener('pageshow', this.#checkDeadline);
    window.removeEventListener('focus', this.#checkDeadline);
    document.removeEventListener('visibilitychange', this.#checkDeadline);
  }

  /**
   * Replaces a working socket at once. Only a resume can tell the server that
   * a viewer needs a new offer; without a working socket the next one does.
   */
  public resumeNow(): void {
    const socket = this.#socket;
    if (!socket || this.#state !== 'connected' || !this.#advance({ type: 'lost' })) return;
    this.#socket = null;
    socket.close(1000, 'new offer needed');
    this.#open(true);
  }

  public send(message: ClientMessage): void {
    if (this.#socket?.readyState !== WebSocket.OPEN) {
      throw new Error('Signaling is not connected.');
    }
    this.#socket.send(JSON.stringify(message));
  }

  public disconnect(sendLeave = true): void {
    this.#stopDeadline();
    this.#stopped = true;
    if (this.#reconnectTimer !== null) {
      window.clearTimeout(this.#reconnectTimer);
      this.#reconnectTimer = null;
    }
    if (sendLeave && this.#socket?.readyState === WebSocket.OPEN) {
      this.send({
        type: 'peer:leave',
        protocolVersion: PROTOCOL_VERSION,
        requestId: crypto.randomUUID(),
      });
    }
    this.#socket?.close(1000, 'session ended');
    this.#socket = null;
    this.#setState('closed');
  }

  #open(reconnecting: boolean): void {
    this.#setState(reconnecting ? 'reconnecting' : 'connecting');
    const socket = this.#webSocketFactory(this.#options.url);
    this.#watch = { kind: 'authenticating' };
    this.#socket = socket;
    let resumeAttempted = false;
    socket.addEventListener('open', () => {
      if (this.#socket !== socket) {
        socket.close(1000, 'superseded');
        return;
      }
      this.#setState('authenticating');
      const token = this.#storage.getItem(
        storageKeys.resumeToken(this.#options.roomId, this.#options.role),
      );
      resumeAttempted = token !== null;
      const authentication: ClientMessage = token
        ? {
            type: 'session:resume',
            protocolVersion: PROTOCOL_VERSION,
            requestId: crypto.randomUUID(),
            roomId: this.#options.roomId,
            resumeToken: token,
            ...(this.#options.needsViewerOffer?.() ? { needsOffer: true } : {}),
          }
        : this.#options.authentication;
      socket.send(JSON.stringify(authentication));
    });
    socket.addEventListener('message', (event: MessageEvent<unknown>) => {
      if (this.#socket !== socket) return;
      if (typeof event.data !== 'string') {
        this.#dropProtocolError(socket);
        return;
      }
      try {
        const message = parseServerMessage(event.data);
        const replyTo = message.type === 'ice:configuration' || message.type === 'error'
          ? message.requestId : null;
        this.#watch = advanceWatch(this.#watch, sampleClock(), message.type === 'auth:succeeded'
          ? { type: 'authenticated' } : { type: 'received', replyTo });
        if (this.#watch.kind === 'lost') {
          this.#dropSilentSocket(socket);
          return;
        }
        if (message.type === 'auth:succeeded' || message.type === 'room:snapshot') {
          if (!this.#advance({
            type: message.type === 'auth:succeeded' ? 'authenticated' : 'snapshot',
            seconds: message.snapshot.expiresInSeconds,
          })) return;
        }
        if (message.type === 'heartbeat:ping') {
          this.send({
            type: 'heartbeat:pong',
            protocolVersion: PROTOCOL_VERSION,
            nonce: message.nonce,
          });
          return;
        }
        if (message.type === 'auth:identity-challenge') {
          void this.#answerIdentityChallenge(socket, message.requestId, message.nonce);
          this.#options.onMessage(message);
          return;
        }
        if (message.type === 'auth:succeeded') {
          this.#storage.setItem(
            storageKeys.resumeToken(this.#options.roomId, this.#options.role),
            message.resumeToken,
          );
          this.#attempt = 0;
          this.#setState('connected');
        } else if (message.type === 'auth:failed') {
          this.#storage.removeItem(
            storageKeys.resumeToken(this.#options.roomId, this.#options.role),
          );
          if (resumeAttempted && !this.#stopped) {
            // The resume was rejected (expired grace, restarted server, …).
            // The token is gone now, so a fresh connection re-runs the
            // original authentication instead of surfacing a failure.
            socket.close(1000, 'resume rejected');
            this.#socket = null;
            this.#open(true);
            return;
          }
          // The original authentication was definitively rejected (bad
          // secret, not on a friends-only allowlist, …). Reconnecting would
          // re-run the identity challenge into the same rejection forever,
          // so the client stops; recovery is a fresh connect().
          this.#stopped = true;
          this.#stopDeadline();
          this.#setState('failed');
        }
        this.#options.onMessage(message);
      } catch {
        this.#dropProtocolError(socket);
      }
    });
    socket.addEventListener('close', () => {
      if (this.#socket !== socket) return;
      this.#socket = null;
      if (!this.#stopped) this.#scheduleReconnect();
    });
    socket.addEventListener('error', () => {
      if (this.#socket === socket) socket.close();
    });
  }

  async #answerIdentityChallenge(socket: WebSocket, requestId: string, nonce: string): Promise<void> {
    if (!this.#options.identity) return;
    let proof: { publicKey: string; signature: string } | null = null;
    try {
      const payload = identityChallengePayload('room-auth', this.#options.url, nonce);
      proof = await this.#options.identity(new TextEncoder().encode(payload));
    } catch {
      proof = null;
    }
    if (!proof || this.#socket !== socket || socket.readyState !== WebSocket.OPEN) return;
    socket.send(
      JSON.stringify({
        type: 'auth:identity',
        protocolVersion: PROTOCOL_VERSION,
        requestId,
        publicKey: proof.publicKey,
        signature: proof.signature,
      } satisfies ClientMessage),
    );
  }

  #scheduleReconnect(): void {
    if (!this.#advance({ type: 'lost' })) return;
    this.#setState('reconnecting');
    const delay = reconnectDelay(this.#attempt, secureJitter());
    this.#attempt += 1;
    this.#reconnectTimer = window.setTimeout(() => {
      this.#reconnectTimer = null;
      if (!this.#stopped) this.#open(true);
    }, delay);
  }

  /**
   * A frame this client cannot parse is a recoverable protocol error: drop the
   * socket and reconnect (resuming the session), rather than reporting the
   * terminal `failed` that only an authentication rejection means.
   */
  #dropProtocolError(socket: WebSocket): void {
    if (this.#socket !== socket) return;
    this.#socket = null;
    // Browsers only accept 1000 or 3000-4999 from a client; 1002 would throw
    // and leave the socket open.
    socket.close(4002, 'protocol error');
    if (!this.#stopped) this.#scheduleReconnect();
  }

  #setState(state: SignalingState): void {
    if (state === this.#state) return;
    this.#state = state;
    this.#options.onStateChange(state);
  }
}

export function reconnectDelay(attempt: number, jitter: number): number {
  const base = Math.min(500 * 2 ** Math.min(attempt, 5), 10_000);
  return Math.round(base * (0.75 + Math.max(0, Math.min(jitter, 1)) * 0.5));
}

function secureJitter(): number {
  const value = new Uint32Array(1);
  crypto.getRandomValues(value);
  return (value[0] ?? 0) / 0xffff_ffff;
}
