import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/group-response-validator.js';
import type { GroupCommand, GroupRequest, GroupResponse, PresenceClientMessage, PresenceServerMessage } from '@/generated/protocol';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { bytesToBase64 } from '@/lib/identity/identity-store';
import { transition, type GroupsState } from './groups-machine';
import { voiceTransition, type VoiceEvent, type VoiceSession } from './voice-session-machine';

interface VoiceMedia {
  start(url: string, token: string, update: (kind: 'connected' | 'failure') => void): void;
  stop(): void;
}

interface Identity {
  publicKeyBase64: string;
  friendCode: string;
  sign: (payload: Uint8Array) => Promise<Uint8Array>;
}

export class GroupsClient {
  constructor(private readonly actingFor?: string, private readonly media?: VoiceMedia) {}

  #voice: VoiceSession = { kind: 'idle' };
  get voice() { return this.#voice; }

  leaveVoice = () => this.#voiceEvent({ kind: 'leave' });

  #voiceEvent(event: VoiceEvent) {
    const prior = this.#voice;
    this.#voice = voiceTransition(prior, event);
    if (prior === this.#voice) return;
    if ((prior.kind === 'connecting' || prior.kind === 'connected') && event.kind !== 'connected') {
      this.media?.stop();
    }
    // Join, grant, denial and disconnect are published with their socket transition.
    if (event.kind === 'leave' || event.kind === 'connected' || event.kind === 'failure') this.#update(this.#state);
  }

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
    const response = message as GroupResponse;
    const next = transition(this.#state, { kind: 'response', response, linked: !!this.actingFor });
    if (next === this.#state) return;
    window.clearTimeout(this.#timeout);
    if (next.kind === 'failed' || next.kind === 'recovered') this.close();
    if (next.kind === 'ready' && this.#state.kind === 'pending' && this.#state.command.type === 'joinVoice') {
      const { result, requestId: id } = response;
      if (result.type === 'error') {
        const message = result.error === 'unavailable' ? 'Voice is unavailable. Ask the server operator to enable voice.'
          : result.error === 'rateLimited' ? 'Too many voice requests. Wait a moment and try again.'
          : 'Could not join voice. Refresh your groups and check channel access.';
        this.#voiceEvent({ kind: 'denied', id, message });
      } else if (result.reply.type === 'voiceJoined') {
        this.#voiceEvent({ kind: 'grant', id });
        if (this.#voice.kind === 'connecting' && this.#voice.id === id) {
          const update = (kind: 'connected' | 'failure') => this.#voiceEvent({ kind, id });
          if (this.media) this.media.start(new URL('/api/v1/voice', url).href, result.reply.token, update);
          else update('failure');
        }
      }
    }
    this.#update(next);
  }

  send = (command: GroupCommand) => {
    const socket = this.#socket;
    if (!socket || socket.readyState !== WebSocket.OPEN) return this.#fail();
    const requestId = ++this.#requestId;
    const next = transition(this.#state, { kind: 'request', command, requestId });
    if (next === this.#state) return;
    if (command.type === 'joinVoice') {
      this.#voiceEvent({ kind: 'join', id: requestId, groupId: command.groupId, channelId: command.channelId });
    }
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
    this.#voiceEvent({ kind: 'disconnect' });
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
    if (state.kind === 'ready') {
      const voice = this.#voice;
      if ('channelId' in voice && !state.groups.some(group => group.id === voice.groupId &&
          group.channels.some(channel => channel.kind === 'voice' && channel.id === voice.channelId))) {
        this.leaveVoice();
        return;
      }
      if (voice.kind === 'releasing') {
        this.#voice = voiceTransition(voice, { kind: 'released' });
        this.send({ type: 'leaveVoice' });
        return;
      }
    }
    this.#listeners.forEach(listener => listener());
  }
}
