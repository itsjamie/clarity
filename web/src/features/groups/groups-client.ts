import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/group-response-validator.js';
import type { GroupCommand, GroupRequest, GroupResponse, PresenceClientMessage, PresenceServerMessage } from '@/generated/protocol';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { bytesToBase64 } from '@/lib/identity/identity-store';
import { transition, type GroupsState } from './groups-machine';

interface Identity {
  publicKeyBase64: string;
  friendCode: string;
  sign: (payload: Uint8Array) => Promise<Uint8Array>;
}

export class GroupsClient {
  constructor(private readonly actingFor?: string) {}

  #state: GroupsState = { kind: 'connecting' };
  #socket?: WebSocket;
  #requestId = 0;
  #timeout?: number;
  #refresh?: number;
  readonly #listeners = new Set<() => void>();

  getSnapshot() { return this.#state; }

  subscribe(listener: () => void) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  connect(identity: Identity) {
    this.close();
    this.#update({ kind: 'connecting' });
    const url = groupsUrl();
    let socket: WebSocket;
    try {
      socket = new WebSocket(url);
    } catch {
      this.#fail();
      return;
    }
    this.#socket = socket;
    this.#deadline(socket);
    socket.onclose = () => {
      if (socket === this.#socket) this.#fail();
    };
    socket.onmessage = (event: MessageEvent<unknown>) => {
      if (socket !== this.#socket) return;
      void this.#receive(socket, url, identity, event.data).catch(() => {
        if (socket === this.#socket) this.#fail();
      });
    };
    this.#refresh = window.setInterval(() => {
      if (socket === this.#socket && this.#state.kind === 'ready') this.send({ type: 'list' });
    }, 30_000);
  }

  async #receive(socket: WebSocket, url: string, identity: Identity, data: unknown) {
    if (typeof data !== 'string') return this.#fail();
    const message: unknown = JSON.parse(data);
    if (this.#state.kind === 'connecting' || this.#state.kind === 'authenticating') {
      const auth = message as PresenceServerMessage;
      if (auth.protocolVersion !== PROTOCOL_VERSION) return this.#fail();
      if (this.#state.kind === 'connecting' && auth.type === 'presence:challenge' && typeof auth.nonce === 'string') {
        this.#update(transition(this.#state, { kind: 'challenge' }));
        const payload = identityChallengePayload('groups', url, auth.nonce);
        const signature = await identity.sign(new TextEncoder().encode(payload));
        if (this.#socket !== socket || socket.readyState !== WebSocket.OPEN) return;
        socket.send(JSON.stringify({
          type: 'presence:hello', protocolVersion: PROTOCOL_VERSION,
          publicKey: identity.publicKeyBase64, signature: bytesToBase64(signature),
        } satisfies PresenceClientMessage));
        return;
      }
      if (this.#state.kind === 'authenticating' && auth.type === 'presence:ready' && auth.code === identity.friendCode) {
        this.send({ type: 'list' });
        return;
      }
      return this.#fail();
    }
    if (!validate(message)) return this.#fail();
    const next = transition(this.#state, { kind: 'response', response: message as GroupResponse, linked: !!this.actingFor });
    if (next === this.#state) return;
    window.clearTimeout(this.#timeout);
    if (next.kind === 'failed' || next.kind === 'recovered') this.close();
    this.#update(next);
  }

  send = (command: GroupCommand) => {
    const socket = this.#socket;
    if (!socket || socket.readyState !== WebSocket.OPEN) return this.#fail();
    const requestId = ++this.#requestId;
    const next = transition(this.#state, { kind: 'request', command, requestId });
    if (next === this.#state) return;
    this.#update(next);
    this.#deadline(socket);
    try {
      socket.send(JSON.stringify({ requestId, command, ...(this.actingFor && { actingFor: this.actingFor }) } satisfies GroupRequest));
    } catch {
      this.#fail();
    }
  };

  dismiss = () => this.#update(transition(this.#state, { kind: 'dismiss' }));

  close() {
    const socket = this.#socket;
    this.#socket = undefined;
    window.clearInterval(this.#refresh);
    window.clearTimeout(this.#timeout);
    socket?.close();
  }

  #deadline(socket: WebSocket) {
    window.clearTimeout(this.#timeout);
    const state = this.#state;
    this.#timeout = window.setTimeout(() => {
      if (socket === this.#socket && (this.#state === state || this.#state.kind === 'authenticating')) {
        this.#fail();
      }
    }, 15_000);
  }

  #fail() {
    this.close();
    this.#update(transition(this.#state, { kind: 'disconnect' }));
  }

  #update(state: GroupsState) {
    this.#state = state;
    this.#listeners.forEach(listener => listener());
  }
}
