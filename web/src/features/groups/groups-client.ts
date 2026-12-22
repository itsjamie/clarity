import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/group-response-validator.js';
import type { GroupRequest, GroupResponse, IceConfiguration, PresenceClientMessage, PresenceServerMessage } from '@/generated/protocol';
import { IceRefreshScheduler } from '@/lib/webrtc/ice-refresh-scheduler';
import { identityChallengePayload } from '@/lib/identity/identity-challenge';
import { bytesToBase64 } from '@/lib/identity/identity-store';
import { transition, type GroupsState, type LocalCommand } from './groups-machine';
import { backgroundRead, channelAfter, closeChannel, missedRefresh, latestQuery, unreadRefresh, type ChannelState } from './channel-machine';
import { recover, remaining, type VoiceRecovery, type RecoveryEvent } from './voice-recovery-machine';
import { joinDelays, voiceAvailable, voiceTransition, type VoiceEvent, type VoiceSession, type VoiceTarget } from './voice-session-machine';

const clock = () => ({ wall: Date.now(), monotonic: performance.now() });

interface VoiceMedia {
  start(url: string, token: string, update: (kind: 'connected' | 'failure') => void, ice?: IceConfiguration): void;
  refreshIce(ice: IceConfiguration): boolean;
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

  readonly #ice = new IceRefreshScheduler({
    retryMs: 3000,
    requestRefresh: () => {
      if (this.#state.kind === 'ready' && this.#voice.kind === 'connected') this.send({ type: 'refreshVoice' });
    },
  });
  #identity?: Identity;
  #recovery: VoiceRecovery = { kind: 'inactive' };
  #alarm?: number;
  get recovery() { return this.#recovery; }

  leaveVoice = () => {
    this.#recover({ kind: 'stop' });
    this.#voiceEvent({ kind: 'leave' });
    this.#notify();
  };

  #notify() { this.#listeners.forEach(listener => listener()); }

  #recover(event: RecoveryEvent) {
    const next = recover(this.#recovery, event);
    if (next === this.#recovery) return;
    this.#recovery = next;
    window.clearTimeout(this.#alarm);
    if (next.kind === 'inactive') return;
    const budget = remaining(next, clock());
    this.#alarm = window.setTimeout(() => {
      if (this.#recovery !== next) return;
      if (next.kind === 'attempting') {
        this.#giveUp();
        return;
      }
      if (this.#expired()) return;
      this.#recover({ kind: 'retry', now: clock() });
      if (!this.#socket && this.#identity) this.#dial(this.#identity);
      else if (this.#state.kind === 'ready') this.send({ type: 'list' });
      // A pending command owns the socket until its response arrives.
    }, Math.ceil(next.kind === 'waiting' ? Math.min(next.delay, budget) : budget));
  }

  #expired() {
    if (this.#recovery.kind === 'inactive' || remaining(this.#recovery, clock()) > 0) return false;
    this.#giveUp();
    return true;
  }

  /** Only voice ran out of time. A usable group session keeps its page. */
  #giveUp() {
    if (this.#state.kind !== 'ready' && this.#state.kind !== 'pending') return this.#fail();
    this.#recover({ kind: 'stop' });
    this.#voiceEvent({ kind: 'expired' });
    this.#notify();
  }

  #interrupted() {
    if (this.#voice.kind === 'connected') {
      this.#recover({ kind: 'interrupted', target: this.#voice, now: clock() });
    } else {
      this.#recover({ kind: 'transient', now: clock() });
    }
  }

  #transportLost() {
    this.#interrupted();
    this.#dropSocket();
    this.#update(transition(this.#state, { kind: 'disconnect' }));
  }

  #voiceEvent(event: VoiceEvent) {
    const prior = this.#voice;
    if ((event.kind === 'failure' || event.kind === 'connected') &&
        (prior.kind === 'connecting' || prior.kind === 'connected') && prior.id === event.id) {
      if (this.#expired()) return;
      if (event.kind === 'failure') this.#interrupted();
      else this.#recover({ kind: 'stop' });
    }
    this.#voice = voiceTransition(prior, event);
    if (prior === this.#voice) return;
    if ((prior.kind === 'connecting' || prior.kind === 'connected') && event.kind !== 'connected') {
      this.#ice.stop();
      this.media?.stop();
    }
    if (this.#voice.kind === 'waiting') {
      const { id, attempt } = this.#voice;
      // A retired wait ignores this by id, so the timer needs no cancellation.
      window.setTimeout(() => this.#voiceEvent({ kind: 'due', id }), joinDelays[attempt - 1]);
    }
    // Join, grant, denial and disconnect are published with their socket transition.
    if (event.kind === 'leave' || event.kind === 'connected' || event.kind === 'failure' || event.kind === 'due' ||
        event.kind === 'expired') {
      this.#update(this.#state);
    }
  }

  #state: GroupsState = { kind: 'connecting' };
  #chat: ChannelState = { kind: 'closed' };
  get chat() { return this.#chat; }
  closeChat = () => {
    this.#chat = closeChannel(this.#chat, this.#state);
    this.#notify();
  };
  /** Show a finished upload only to someone still reading the latest page. */
  uploaded = (target: VoiceTarget) => {
    const query = latestQuery(this.#chat, target);
    if (query && this.#state.kind === 'ready') this.send({ ...query });
  };
  #socket?: WebSocket;
  #requestId = 0;
  #timeout?: number;
  #refresh?: number;
  #poll?: number;
  readonly #listeners = new Set<() => void>();

  getSnapshot() { return this.#state; }

  subscribe(listener: () => void) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  connect(identity: Identity) {
    this.close();
    this.#identity = identity;
    this.#dial(identity);
  }

  #dial(identity: Identity) {
    this.#update({ kind: 'connecting' });
    const url = groupsUrl();
    let socket: WebSocket;
    try {
      socket = new WebSocket(url + '?watch=roster&archives=1');
    } catch {
      this.#fail();
      return;
    }
    this.#socket = socket;
    this.#deadline(socket);
    socket.onclose = event => {
      if (socket !== this.#socket) return;
      if (event?.code === 4003 || event?.code === 1008) this.#fail('accessChanged');
      else this.#transportLost();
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
    this.#schedulePoll(socket);
  }

  #schedulePoll(socket: WebSocket) {
    window.clearInterval(this.#poll);
    this.#poll = window.setInterval(() => {
      if (socket === this.#socket && this.#state.kind === 'ready' && this.#chat.kind === 'page') {
        this.send(this.#chat.query);
      }
    }, 5_000);
  }

  async #receive(socket: WebSocket, url: string, identity: Identity, data: unknown) {
    // A group session that outlives recovery still owes this reply its slot.
    if (this.#expired() && this.#state.kind === 'failed') return;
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
    // A busy server refuses the first roster of a redial. Try again within
    // the recovery window, as for any other interruption.
    if (this.#state.kind === 'loading' && response.requestId === this.#state.requestId &&
        this.#recovery.kind !== 'inactive' && response.result.type === 'error' &&
        (response.result.error === 'unavailable' || response.result.error === 'rateLimited')) return this.#transportLost();
    const next = transition(this.#state, { kind: 'response', response, linked: !!this.actingFor });
    if (next === this.#state) return;
    if (response.requestId === 0) return this.#update(next, response);
    window.clearTimeout(this.#timeout);
    if (next.kind === 'failed' || next.kind === 'recovered') this.close();
    if (next.kind === 'ready' && this.#state.kind === 'pending' && this.#state.command.type === 'refreshVoice' &&
        this.#voice.kind === 'connected' && response.result.type === 'ok' && response.result.reply.type === 'voiceRefreshed') {
      const { ice, serverTimestamp } = response.result.reply;
      // Rejection leaves the short retry armed. Never replace a healthy
      // media connection just to apply a new set of relay credentials.
      if (this.media?.refreshIce(ice)) this.#ice.schedule(ice.expiresAt, serverTimestamp);
    }
    if (next.kind === 'ready' && this.#state.kind === 'pending' && this.#state.command.type === 'joinVoice') {
      const { result, requestId: id } = response;
      if (result.type === 'error') {
        if (result.error === 'unavailable' || result.error === 'conflict' || result.error === 'rateLimited') {
          this.#recover({ kind: 'transient', now: clock() });
        } else this.#recover({ kind: 'stop' });
        const message = result.error === 'unavailable' ? 'Voice is busy or unavailable. Try again in a moment. If this continues, ask the server operator to check voice.'
          : result.error === 'rateLimited' ? 'Too many voice requests. Wait a moment and try again.'
          : result.error === 'limitReached' ? 'Could not join voice because the channel or server is full. Try again when someone leaves.'
          : result.error === 'conflict' ? 'Could not join voice because this account is already in voice elsewhere. Leave there first, then try again.'
          : 'Could not join voice. Refresh your groups and check channel access.';
        // Recovery keeps its own backoff and deadline.
        const busy = result.error === 'unavailable' && this.#recovery.kind === 'inactive';
        this.#voiceEvent({ kind: 'denied', id, message, busy });
      } else if (result.reply.type === 'voiceJoined') {
        this.#voiceEvent({ kind: 'grant', id });
        if (this.#voice.kind === 'connecting' && this.#voice.id === id) {
          const update = (kind: 'connected' | 'failure') => this.#voiceEvent({ kind, id });
          const { ice, serverTimestamp } = result.reply;
          if (ice) this.#ice.schedule(ice.expiresAt, serverTimestamp ?? '');
          if (this.media) this.media.start(new URL('/api/v1/voice', url).href, result.reply.token, update, ice);
          else update('failure');
        }
      }
    }
    this.#update(next, response);
  }

  send = (command: LocalCommand) => {
    if (command.type === 'joinVoice' && ((this.#state.kind !== 'ready' && this.#state.kind !== 'pending') ||
        !voiceAvailable(this.#state.groups, command))) return;
    // Observer callbacks belong to the exact page that installed them.
    if (command.type === 'markRead' && (this.#chat.kind !== 'page' ||
        this.#chat.read.kind === 'none' || this.#chat.read.command !== command)) return;
    if (this.#state.kind !== 'pending') this.#request(command);
    else if (backgroundRead(this.#state, this.#chat)) this.#hold(command);
  };

  #hold(command: LocalCommand) {
    this.#state = transition(this.#state, { kind: 'hold', command });
    this.#notify();
  }

  #request(command: LocalCommand) {
    const socket = this.#socket;
    // The close event is still to come. Only its code can tell an access
    // denial from an interruption, so failing here would lose the reason.
    if (socket?.readyState === WebSocket.CLOSING) return this.#notify();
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
      const wire = command.type === 'list' ? { type: 'list' } as const : command;
      socket.send(JSON.stringify({ requestId, command: wire, ...(this.actingFor && { actingFor: this.actingFor }) } satisfies GroupRequest));
    } catch {
      this.#fail();
    }
  }

  dismiss = () => this.#update(transition(this.#state, { kind: 'dismiss' }));

  close() {
    this.#recover({ kind: 'stop' });
    this.#identity = undefined;
    this.#dropSocket();
  }

  #dropSocket() {
    const socket = this.#socket;
    this.#socket = undefined;
    this.#voiceEvent({ kind: 'disconnect' });
    window.clearInterval(this.#refresh);
    window.clearInterval(this.#poll);
    window.clearTimeout(this.#timeout);
    socket?.close();
  }

  #deadline(socket: WebSocket) {
    window.clearTimeout(this.#timeout);
    const state = this.#state;
    this.#timeout = window.setTimeout(() => {
      if (socket === this.#socket && (this.#state === state || this.#state.kind === 'authenticating' ||
          (state.kind === 'pending' && this.#state.kind === 'pending' && state.requestId === this.#state.requestId))) {
        this.#transportLost();
      }
    }, 15_000);
  }

  #fail(kind: 'disconnect' | 'accessChanged' = 'disconnect') {
    this.close();
    this.#update(transition(this.#state, { kind }));
  }

  #update(state: GroupsState, response?: GroupResponse) {
    const prior = this.#state;
    const previousChat = this.#chat;
    this.#chat = channelAfter(this.#chat, prior, state, response);
    if (state.kind === 'ready' && prior.kind === 'pending' && missedRefresh(previousChat, prior, response)) {
      state = { ...state, notice: prior.notice };
    }
    // Only the matching history retry can resolve a refresh or expired cursor warning.
    if (previousChat.kind === 'interrupted' && this.#chat.kind === 'page' &&
        this.#chat.query === previousChat.query && state.kind === 'ready' && state.notice.kind === 'error' &&
        ['unavailable', 'rateLimited', 'notFound'].includes(state.notice.error)) {
      state = transition(state, { kind: 'dismiss' });
    }
    this.#state = state;
    const voice = this.#voice;
    const recovery = this.#recovery;
    const held = state.kind === 'ready' && prior.kind === 'pending' ? prior.held : undefined;
    // Roster pushes can revoke a grant before the command slot is free.
    // Only the leave command waits for the pending response.
    if ((state.kind === 'ready' || state.kind === 'pending') &&
        (('channelId' in voice && !voiceAvailable(state.groups, voice)) ||
         (recovery.kind !== 'inactive' && !voiceAvailable(state.groups, recovery.target)))) {
      if (voice.kind !== 'releasing') {
        this.leaveVoice();
        if (held) this.#resume(held);
        return;
      }
      // A media failure may already have queued leave behind this reply.
      // Stop recovery without losing the first chance to send that leave.
      this.#recover({ kind: 'stop' });
    }
    if (state.kind === 'ready') {
      if (recovery.kind === 'attempting' && (voice.kind === 'idle' || voice.kind === 'failed')) {
        this.send({ type: 'joinVoice', ...recovery.target });
        if (held) this.#resume(held);
        return;
      }
      if (voice.kind === 'releasing') {
        this.#voice = voiceTransition(voice, { kind: 'released' });
        this.send({ type: 'leaveVoice' });
        if (held) this.#resume(held);
        return;
      }
      if (voice.kind === 'due') {
        this.send({ type: 'joinVoice', groupId: voice.groupId, channelId: voice.channelId });
        if (held) this.#resume(held);
        return;
      }
      if (held) {
        this.#resume(held);
        return;
      }
      const query = response?.result.type === 'ok' && unreadRefresh(this.#chat, prior, state);
      if (query && this.#socket) {
        this.#schedulePoll(this.#socket);
        this.send(query);
        return;
      }
    }
    this.#notify();
  }

  /** Voice controls go first. The held command keeps its turn behind them. */
  #resume(command: LocalCommand) {
    if (this.#state.kind === 'pending') return this.#hold(command);
    if (this.#state.kind === 'ready') this.send(command);
    // A changed roster can refuse it.
    this.#notify();
  }
}
