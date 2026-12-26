import { voiceGrant, type VoiceGrant } from '@/features/voice/voice-machine';
import { groupsUrl, PROTOCOL_VERSION } from '@/config/environment';
import validate from '@/generated/group-response-validator.js';
import type { GroupError, GroupRequest, GroupResponse, IceConfiguration, PresenceServerMessage } from '@/generated/protocol';
import { reconnectDelay } from '@/lib/signaling/signaling-client';
import { IceRefreshScheduler } from '@/lib/webrtc/ice-refresh-scheduler';
import { callState, callTarget, type Call } from './call-state';
import { channelAfter, channelTransition, conversationKey, cursorOf, hasPlace, isArchive, isChannelCommand, keptAfter, keptPage, onLatest, opensItself, sameConversation, unreadRefresh, wantedRead, type ChannelEvent, type ChannelState, type Conversation, type Read, type Shown, type Step } from './channel-machine';
import { settled, type Outcome } from './command-outcome';
import { connectionTransition, lacksGroups, lastRoster, type Connection, type ConnectionEvent, type Roster } from './connection-machine';
import { sentCommand, transition, type GroupsState, type LocalCommand } from './groups-machine';
import type { MediaReport } from './group-media';
import { hello, type Signer } from './hello';
import { ProfilePublisher } from './profile-publisher';
import { Readings, type Sight } from './readings';
import { recover, remaining, type RecoveryEvent, type VoiceRecovery } from './voice-recovery-machine';
import { joinDelays, voiceAvailable, voiceTransition, type CallEnd, type VoiceEvent, type VoiceSession, type VoiceTarget } from './voice-session-machine';

const clock = () => ({ wall: Date.now(), monotonic: performance.now() });

interface VoiceMedia {
  /** `back` tells a call that goes on after a lost connection from a new one. */
  start(url: string, token: string, update: (report: MediaReport) => void, ice: IceConfiguration | undefined, back: boolean, grant: VoiceGrant): void;
  refreshIce(ice: IceConfiguration): boolean;
  stop(): void;
}

interface Options {
  /** The primary key of a linked or recovered account. */
  actingFor?: string;
  media?: VoiceMedia;
  /** Whether the server has groups. Asked only when it never answered. */
  supported?: (url: string) => Promise<boolean>;
  /** Called with every step of the socket, before anyone else hears of it. */
  stepped?: (step: Step) => void;
}

interface Waiting { outcome: Promise<Outcome>; settle: (outcome: Outcome) => void }

/** A browser cannot see why a WebSocket was refused. The server has no such
 * address at all while groups are off. */
async function supported(url: string) {
  const response = await fetch(url.replace(/^ws/u, 'http'), { cache: 'no-store' });
  return response.status !== 404;
}

/** Runs one account's connection to the group server. The machines decide, and
 * this carries out what they ask for: sockets, timers, requests and media. */
export class GroupsClient {
  constructor(private readonly options: Options = {}) {
    this.#profile = new ProfilePublisher(!options.actingFor, () => this.#shareName());
  }

  readonly #profile: ProfilePublisher;

  #state: GroupsState = { kind: 'connecting' };
  #connection: Connection = { kind: 'closed' };
  #chat: ChannelState = { kind: 'closed' };
  #kept: ReadonlyMap<string, Shown> = new Map();
  #attended?: Conversation;
  /** What the person at this device sees of it. */
  #sight?: Sight;
  readonly #readings = new Readings();
  #voice: VoiceSession = { kind: 'idle' };
  #recovery: VoiceRecovery = { kind: 'inactive' };

  #identity?: Signer;
  #socket?: WebSocket;
  #requestId = 0;
  #alarm?: number;
  #redial?: number;
  #timeout?: number;
  #refresh?: number;
  #poll?: number;
  readonly #waiting = new Map<LocalCommand, Waiting>();
  readonly #listeners = new Set<() => void>();
  #updateDepth = 0;
  readonly #ice = new IceRefreshScheduler({
    retryMs: 3000,
    requestRefresh: () => {
      if (this.#state.kind === 'ready' && this.#voice.kind === 'connected') this.#request({ type: 'refreshVoice' });
    },
  });

  get state() { return this.#state; }
  get connection() { return this.#connection; }
  get chat() { return this.#chat; }
  /** Everything in memory that people wrote. */
  get pages() {
    const kept = [...this.#kept.values()].map(({ page }) => page);
    return this.#chat.kind === 'page' ? [this.#chat.page, ...kept] : kept;
  }
  get call(): Call { return callState(this.#voice, this.#recovery, this.#heldJoins.at(-1)); }
  /** The last confirmed roster, from this socket or the one before it. */
  get roster(): Roster | undefined {
    return this.#state.kind === 'ready' || this.#state.kind === 'pending' ? this.#state : lastRoster(this.#connection);
  }

  /** Joins that the user asked for and that still wait for the socket. */
  get #heldJoins() {
    const held = this.#state.kind === 'pending' ? this.#state.held : [];
    return held.flatMap(command => command.type === 'joinVoice' ? [command] : []);
  }

  subscribe(listener: () => void) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  #notify() {
    if (this.#updateDepth === 0) this.#listeners.forEach(listener => listener());
  }

  // Connection

  /** Connects, or tries again after a failure. */
  open(identity: Signer) {
    this.#identity = identity;
    this.#profile.follow(identity.code);
    this.#connect({ kind: 'open' });
    this.#dial();
  }

  /** The network or the tab is back. Do not sit out the delay of a lost
   * connection, and catch up with whatever a throttled tab missed. */
  wake = () => {
    if (this.#connection.kind === 'connecting' || this.#connection.kind === 'reconnecting') this.#dial();
    else if (lacksGroups(this.#connection)) this.#askAgain();
    else if (this.#state.kind === 'ready') this.#request({ type: 'list' });
  };

  /** Ends the call, forgets every message and disconnects. The last roster
   * stays for a quick return. */
  close() {
    const roster = this.roster;
    this.#recover({ kind: 'stop' });
    this.#voiceEvent({ kind: 'leave' });
    this.#identity = undefined;
    this.#profile.rest();
    this.#dropSocket();
    this.#connect({ kind: 'closed', roster });
    this.#show(channelTransition(this.#chat, { kind: 'close' }));
    this.#kept = new Map();
    this.#readings.forget();
    this.#update(transition(this.#state, { kind: 'disconnect' }));
  }

  #connect(event: ConnectionEvent) {
    const next = connectionTransition(this.#connection, event);
    if (next === this.#connection) return;
    this.#connection = next;
    window.clearTimeout(this.#redial);
    if (lacksGroups(next)) return this.#askLater();
    if (event.kind !== 'lost' && event.kind !== 'denied') return;
    if (next.kind !== 'connecting' && next.kind !== 'reconnecting') return;
    this.#redial = window.setTimeout(() => this.#dial(), reconnectDelay(next.attempt, Math.random()));
  }

  #dial() {
    const identity = this.#identity;
    if (!identity || this.#socket) return;
    window.clearTimeout(this.#redial);
    this.#update({ kind: 'connecting' });
    const url = groupsUrl();
    let socket: WebSocket;
    try {
      socket = new WebSocket(url + '?watch=roster&archives=1');
    } catch {
      return this.#fail('connection');
    }
    this.#socket = socket;
    this.#deadline(socket);
    socket.onclose = event => {
      if (socket !== this.#socket) return;
      if (event?.code === 4003 || event?.code === 1008) return this.#denied();
      if (this.#state.kind === 'connecting' && this.#connection.kind === 'connecting') this.#ask(url);
      this.#transportLost();
    };
    socket.onmessage = (event: MessageEvent<unknown>) => {
      if (socket !== this.#socket) return;
      void this.#receive(socket, url, identity, event.data).catch(() => {
        if (socket === this.#socket) this.#fail('connection');
      });
    };
    this.#refresh = window.setInterval(() => {
      if (socket === this.#socket && this.#state.kind === 'ready') this.#request({ type: 'list' });
    }, 30_000);
    this.#poll = window.setInterval(() => { if (socket === this.#socket) this.#readAgain(); }, 1_000);
  }

  #supported(url: string) { return (this.options.supported ?? supported)(url); }

  /** The server never answered. Find out whether it has groups at all. */
  #ask(url: string) {
    void this.#supported(url).then(yes => {
      if (yes || this.#connection.kind !== 'connecting') return;
      this.#fail('disabled');
    }, () => undefined);
  }

  /** Someone may turn groups on at any time. Until then nothing on screen
   * changes, because there is nothing to connect to. */
  #askLater() {
    window.clearTimeout(this.#redial);
    this.#redial = window.setTimeout(() => this.#askAgain(), 60_000);
  }

  #askAgain() {
    const without = this.#connection;
    this.#askLater();
    void this.#supported(groupsUrl()).then(yes => {
      if (yes && without === this.#connection && this.#identity) this.open(this.#identity);
    }, () => undefined);
  }

  async #receive(socket: WebSocket, url: string, identity: Signer, data: unknown) {
    this.#expired();
    if (typeof data !== 'string') return this.#fail('connection');
    const message: unknown = JSON.parse(data);
    if (this.#state.kind === 'connecting' || this.#state.kind === 'authenticating') {
      const auth = message as PresenceServerMessage;
      if (auth.protocolVersion !== PROTOCOL_VERSION) return this.#fail('connection');
      if (this.#state.kind === 'connecting' && auth.type === 'presence:challenge' && typeof auth.nonce === 'string') {
        this.#update(transition(this.#state, { kind: 'challenge' }));
        const answer = await hello(identity, url, auth.nonce);
        if (this.#socket === socket && socket.readyState === WebSocket.OPEN) socket.send(answer);
        return;
      }
      if (this.#state.kind === 'authenticating' && auth.type === 'presence:ready' && auth.code === identity.code) {
        return this.#request({ type: 'list' });
      }
      return this.#fail('connection');
    }
    if (!validate(message)) return this.#fail('connection');
    const response = message as GroupResponse;
    const { result } = response;
    // A busy server refuses the first roster of a socket. That is one more
    // interruption, not an answer.
    if (this.#state.kind === 'loading' && response.requestId === this.#state.requestId && result.type === 'error' &&
        (result.error === 'unavailable' || result.error === 'rateLimited')) return this.#transportLost();
    const next = transition(this.#state, { kind: 'response', response, linked: !!this.options.actingFor });
    if (next === this.#state) return;
    if (response.requestId === 0) return this.#update(next, response);
    window.clearTimeout(this.#timeout);
    if (next.kind === 'failed') return this.#fail(next.error, next, response);
    if (next.kind === 'recovered') {
      this.#recover({ kind: 'stop' });
      this.#dropSocket();
      this.#connect({ kind: 'closed' });
      return this.#update(next, response);
    }
    if (next.kind === 'ready' && this.#state.kind === 'pending') this.#voiceReply(url, this.#state.command, response);
    this.#update(next, response);
  }

  #transportLost() {
    const roster = this.roster;
    this.#interrupted();
    this.#dropSocket();
    this.#connect({ kind: 'lost', roster });
    this.#update(transition(this.#state, { kind: 'disconnect' }));
  }

  /** The server closed the socket over access. That ends the call for good. */
  #denied() {
    if (callTarget(this.call)) this.#revoke();
    this.#dropSocket();
    this.#connect({ kind: 'denied' });
    this.#update(transition(this.#state, { kind: 'accessChanged' }));
  }

  /** Trying again by itself would only meet the same answer. */
  #fail(error: Extract<Connection, { kind: 'failed' }>['error'], state: GroupsState = transition(this.#state, { kind: 'disconnect' }),
    response?: GroupResponse) {
    this.#recover({ kind: 'stop' });
    this.#dropSocket();
    this.#connect({ kind: 'failed', error });
    this.#update(state, response);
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

  // Commands

  /** Sends a command, or lets it wait behind the ones before it. The promise
   * tells how it ended and never rejects. */
  send = (command: LocalCommand): Promise<Outcome> => {
    const known = this.#waiting.get(command);
    if (known) return known.outcome;
    let settle: Waiting['settle'] = () => undefined;
    const outcome = new Promise<Outcome>(resolve => { settle = resolve; });
    this.#waiting.set(command, { outcome, settle });
    // Losing a channel during its call closes the socket, and with it the
    // reply. Leave first.
    const target = callTarget(this.call);
    if (target && (((command.type === 'leave' || command.type === 'delete') && command.groupId === target.groupId) ||
        (command.type === 'deleteChannel' && command.channelId === target.channelId))) this.leaveVoice();
    this.#submit(command);
    return outcome;
  };

  #submit(command: LocalCommand) {
    if (this.#state.kind !== 'ready' && this.#state.kind !== 'pending') {
      return this.#settle(command, { kind: 'unsent', reason: 'offline' });
    }
    if (command.type === 'joinVoice' && !voiceAvailable(this.#state.groups, command)) {
      return this.#settle(command, { kind: 'unsent', reason: 'stale' });
    }
    if (this.#state.kind === 'ready') return this.#request(command);
    this.#state = transition(this.#state, { kind: 'hold', command });
    this.#notify();
  }

  #settle(command: LocalCommand, outcome: Outcome) {
    this.#waiting.get(command)?.settle(outcome);
    this.#waiting.delete(command);
  }

  #request(command: LocalCommand) {
    const socket = this.#socket;
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      this.#settle(command, { kind: 'unsent', reason: 'offline' });
      // The close event is still to come. Only its code can tell an access
      // denial from an interruption, so giving up here would lose the reason.
      return socket?.readyState === WebSocket.CLOSING ? this.#notify() : this.#transportLost();
    }
    const requestId = ++this.#requestId;
    const next = transition(this.#state, { kind: 'request', command, requestId });
    if (next === this.#state) return this.#settle(command, { kind: 'unsent', reason: 'stale' });
    if (command.type === 'joinVoice') {
      this.#voiceEvent({ kind: 'join', id: requestId, groupId: command.groupId, channelId: command.channelId });
    }
    this.#update(next);
    this.#deadline(socket);
    try {
      const { actingFor } = this.options;
      socket.send(JSON.stringify({ requestId, command: sentCommand(command), ...(actingFor && { actingFor }) } satisfies GroupRequest));
    } catch {
      this.#transportLost();
    }
  }

  dismiss = () => this.#update(transition(this.#state, { kind: 'dismiss' }));

  // Messages

  /** Puts a conversation on screen, which opens it unless it is an archive. The
   * returned function takes it off again. Only the conversation on screen is
   * read and polled. */
  attend(target: Conversation) {
    this.#attended = target;
    if (opensItself(this.roster?.groups ?? [], target)) this.#converse({ kind: 'open', target });
    // An archive that was just asked for waits for its place on screen.
    else this.#read();
    return () => {
      if (this.#attended === target) this.#attended = undefined;
    };
  }

  /** Whether a conversation is on screen. */
  attends = (target: Conversation) => sameConversation(this.#attended, target);

  /** Opens an archive, which never opens by itself. */
  openConversation = (target: Conversation) => this.#converse({ kind: 'open', target });
  /** Reads a search, or the history again, in place. */
  turn = (query: Read) => this.#converse({ kind: 'turn', query });
  /** Reads what came before the messages on this page. */
  older = () => this.#converse({ kind: 'older' });
  retryRead = () => this.#converse({ kind: 'retry' });
  /** Shows a finished upload to someone who still reads there. */
  uploaded = (target: Conversation) => {
    if (this.#chat.kind === 'page' && onLatest(this.#chat.query) && sameConversation(this.#chat.query, target)) this.turn(this.#chat.query);
  };
  /** Tells which messages of a conversation are on screen. Only these are read
   * again while nothing else happens. */
  look = (target: Conversation, sight?: Sight) => {
    if (this.#chat.kind !== 'page' || !sameConversation(this.#chat.query, target)) return;
    this.#sight = sight;
    this.#readAgain();
  };

  #converse(event: ChannelEvent) {
    if (event.kind === 'open' || event.kind === 'turn') {
      const target = event.kind === 'open' ? event.target : event.query;
      const back = event.kind === 'open' || onLatest(event.query);
      const last = this.#chat.kind === 'page' && this.#chat.page.messages.at(-1)?.id;
      const shown = keptPage(this.#chat, !this.#sight || this.#sight.last === last);
      const stays = shown && back && sameConversation(shown.query, target);
      if (shown && !stays) {
        const others = [...this.#kept].filter(([key]) => key !== conversationKey(shown.query)).slice(-7);
        this.#kept = new Map([...others, [conversationKey(shown.query), shown]]);
      }
      event = { ...event, kept: back && !stays ? this.#kept.get(conversationKey(target)) : undefined };
    }
    this.#show(channelTransition(this.#chat, event));
    this.#read();
    this.#notify();
  }

  #show(chat: ChannelState) {
    // Other messages come on screen. Nobody said yet which of them, and they
    // may be old, even if they are about the same time.
    if (chat.kind !== 'page' || this.#chat.kind !== 'page' || chat.query !== this.#chat.query) {
      this.#sight = undefined;
      this.#readings.forget();
    }
    this.#chat = chat;
  }

  /** Requests what the conversation on screen still waits for. */
  #read() {
    const query = wantedRead(this.#chat);
    if (query && this.#state.kind === 'ready' && sameConversation(query, this.#attended)) this.#request(query);
  }

  /** Requests what is on screen once more when its last reading is old. In a tab
   * that nobody looks at, that waits. */
  #readAgain() {
    if (document.hidden || this.#state.kind !== 'ready' || this.#chat.kind !== 'page' || !sameConversation(this.#chat.query, this.#attended)) return;
    const now = performance.now();
    const query = this.#readings.due(this.#chat, this.#sight, now);
    if (!query) return;
    this.#readings.asked(now);
    this.#request(query);
  }

  /** Remembers what a reply says about the age of the page. */
  #noteReading(command: LocalCommand, { result }: GroupResponse) {
    if (!isChannelCommand(command)) return;
    const now = performance.now();
    if (result.type === 'error') {
      if (command.type === 'history' || command.type === 'searchMessages') this.#readings.refused(now);
      // The page was not up to date, or this would have worked.
      else if (result.error === 'notFound' || result.error === 'conflict') this.#readings.forget();
    } else if (result.reply.type === 'messages' && this.#chat.kind === 'page' && hasPlace(this.#chat, command, result.reply)) {
      this.#readings.read(result.reply, cursorOf(command), now, isArchive(this.roster?.groups ?? [], command));
    }
  }

  #update(state: GroupsState, response?: GroupResponse) {
    // Starting the next request can synchronously enter another step before
    // the remaining commands are held again. A join must stay visible across
    // that handoff, or the session will think the call ended.
    this.#updateDepth++;
    try {
      this.#step(state, response);
    } finally {
      this.#updateDepth--;
    }
    this.#notify();
  }

  #step(state: GroupsState, response?: GroupResponse) {
    const prior = this.#state;
    const step: Step = { prior, next: state, response, before: this.roster?.groups ?? [] };
    this.#show(channelAfter(this.#chat, step));
    this.#kept = keptAfter(this.#kept, step);
    if (response && prior.kind === 'pending' && response.requestId === prior.requestId) this.#noteReading(prior.command, response);
    this.#state = state;
    if (this.#chat.kind === 'page' && response?.result.type === 'ok' && 'groups' in response.result.reply) {
      const { groupId, channelId } = this.#chat.query;
      const group = response.result.reply.groups.find(({ id }) => id === groupId);
      this.#readings.count(group?.channels.find(({ id }) => id === channelId)?.activity);
    }
    if (state.kind === 'ready' && prior.kind === 'loading') this.#connect({ kind: 'confirmed' });
    this.#profile.step(prior, state, response);
    this.options.stepped?.(step);
    for (const [command, outcome] of settled(prior, state, response)) this.#settle(command, outcome);
    const held = state.kind === 'ready' && prior.kind === 'pending' ? prior.held : [];
    this.#followVoice(state);
    // Voice controls go first. Held commands keep their turn behind them.
    for (const command of held) this.#submit(command);
    this.#catchUp(prior, response);
    this.#shareName();
  }

  /** Everything else that needs the socket goes first. */
  #shareName() {
    const command = this.#state.kind === 'ready' && this.#profile.due();
    if (command) this.#request(command);
  }

  /** Reads messages once nothing else needs the socket. */
  #catchUp(prior: GroupsState, response?: GroupResponse) {
    const state = this.#state;
    if (state.kind !== 'ready') return;
    const target = this.#attended;
    if (target && (this.#chat.kind === 'closed' || !sameConversation(this.#chat.query, target)) &&
        opensItself(state.groups, target)) {
      this.#show(channelTransition(this.#chat, { kind: 'open', target }));
    }
    if (wantedRead(this.#chat)) return this.#read();
    const query = response?.result.type === 'ok' && unreadRefresh(this.#chat, prior, state);
    if (query && sameConversation(query, target)) this.#request(query);
    else this.#readAgain();
  }

  // Voice

  join = (target: VoiceTarget) => {
    // Another channel ends the attempt to get back into the last one.
    if (this.#recovery.kind !== 'inactive') this.leaveVoice();
    return this.send({ type: 'joinVoice', groupId: target.groupId, channelId: target.channelId });
  };

  leaveVoice = () => {
    for (const command of this.#heldJoins) {
      this.#state = transition(this.#state, { kind: 'withdraw', command });
      this.#settle(command, { kind: 'unsent', reason: 'withdrawn' });
    }
    this.#recover({ kind: 'stop' });
    this.#voiceEvent({ kind: 'leave' });
    this.#notify();
  };

  /** Carries out what voice needs from the socket after a step. */
  #followVoice(state: GroupsState) {
    if (state.kind !== 'ready' && state.kind !== 'pending') return;
    const before = this.#voice;
    const recovery = this.#recovery;
    // Roster pushes can revoke a grant before the command slot is free.
    // Only the leave command waits for the pending response.
    if (('channelId' in before && !voiceAvailable(state.groups, before)) ||
        (recovery.kind !== 'inactive' && !voiceAvailable(state.groups, recovery.target))) {
      this.#revoke();
      // A media failure may already have queued leave behind this reply.
      // Do not lose the first chance to send that leave.
      if (before.kind !== 'releasing') return this.#update(this.#state);
    }
    if (state.kind !== 'ready') return;
    const voice = this.#voice;
    if (recovery.kind === 'attempting' && (voice.kind === 'idle' || voice.kind === 'failed')) {
      this.#submit({ type: 'joinVoice', ...recovery.target });
    } else if (voice.kind === 'releasing') {
      this.#voice = voiceTransition(voice, { kind: 'released' });
      this.#submit({ type: 'leaveVoice' });
    } else if (voice.kind === 'due') {
      this.#submit({ type: 'joinVoice', groupId: voice.groupId, channelId: voice.channelId });
    }
  }

  /** Access is gone, and no recovery brings it back. */
  #revoke() {
    const begun = this.#recovery.kind !== 'inactive' || this.#voice.kind === 'connected';
    this.#recover({ kind: 'stop' });
    this.#voiceEvent({ kind: 'revoked', reason: begun ? 'removed' : 'refused' });
  }

  /** The part of a reply that concerns media. */
  #voiceReply(url: string, command: LocalCommand, { result, requestId: id }: GroupResponse) {
    if (command.type === 'refreshVoice' && this.#voice.kind === 'connected' &&
        result.type === 'ok' && result.reply.type === 'voiceRefreshed') {
      const { ice, serverTimestamp } = result.reply;
      // Rejection leaves the short retry armed. Never replace a healthy
      // media connection just to apply a new set of relay credentials.
      if (this.options.media?.refreshIce(ice)) this.#ice.schedule(ice.expiresAt, serverTimestamp);
    }
    if (command.type !== 'joinVoice') return;
    if (result.type === 'error') {
      const transient = result.error === 'unavailable' || result.error === 'conflict' || result.error === 'rateLimited';
      const final = this.#recovery.kind === 'inactive' ? 'refused' : 'removed';
      this.#recover(transient ? { kind: 'transient', now: clock() } : { kind: 'stop' });
      // Recovery keeps its own backoff and deadline.
      const busy = result.error === 'unavailable' && this.#recovery.kind === 'inactive';
      this.#voiceEvent({ kind: 'denied', id, reason: refusals[result.error] ?? final, busy });
    } else if (result.reply.type === 'voiceJoined') {
      this.#voiceEvent({ kind: 'grant', id });
      if (this.#voice.kind !== 'connecting' || this.#voice.id !== id) return;
      const update = (report: MediaReport) => this.#voiceEvent(report === 'outdated' || report === 'forwardingRequired' ? { kind: 'failure', id, reason: report } : { kind: report, id });
      const { ice, serverTimestamp, token } = result.reply;
      if (ice) this.#ice.schedule(ice.expiresAt, serverTimestamp ?? '');
      const back = this.#recovery.kind !== 'inactive';
      if (this.options.media) this.options.media.start(new URL('/api/v1/voice', url).href, token, update, ice, back, voiceGrant(result.reply));
      else update('failure');
    }
  }

  #recover(event: RecoveryEvent) {
    const next = recover(this.#recovery, event);
    if (next === this.#recovery) return;
    this.#recovery = next;
    window.clearTimeout(this.#alarm);
    if (next.kind === 'inactive') return;
    const budget = remaining(next, clock());
    this.#alarm = window.setTimeout(() => {
      if (this.#recovery !== next) return;
      if (next.kind === 'attempting') return this.#giveUp();
      if (this.#expired()) return;
      this.#recover({ kind: 'retry', now: clock() });
      if (!this.#socket) this.#dial();
      else if (this.#state.kind === 'ready') this.#request({ type: 'list' });
      // A pending command owns the socket until its response arrives.
    }, Math.ceil(next.kind === 'waiting' ? Math.min(next.delay, budget) : budget));
  }

  #expired() {
    if (this.#recovery.kind === 'inactive' || remaining(this.#recovery, clock()) > 0) return false;
    this.#giveUp();
    return true;
  }

  /** Only the call ran out of time. The groups around it go on. */
  #giveUp() {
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

  #voiceEvent(event: VoiceEvent) {
    const prior = this.#voice;
    if ((event.kind === 'failure' || event.kind === 'connected') &&
        (prior.kind === 'connecting' || prior.kind === 'connected') && prior.id === event.id) {
      if (this.#expired()) return;
      if (event.kind === 'failure' && !event.reason) this.#interrupted();
      else this.#recover({ kind: 'stop' });
    }
    this.#voice = voiceTransition(prior, event);
    if (prior === this.#voice) return;
    if ((prior.kind === 'connecting' || prior.kind === 'connected') && event.kind !== 'connected') {
      this.#ice.stop();
      this.options.media?.stop();
    }
    if (this.#voice.kind === 'waiting') {
      const { id, attempt } = this.#voice;
      // A retired wait ignores this by id, so the timer needs no cancellation.
      window.setTimeout(() => this.#voiceEvent({ kind: 'due', id }), joinDelays[attempt - 1]);
    }
    // The rest are published with the socket step that caused them.
    if (event.kind === 'leave' || event.kind === 'connected' || event.kind === 'failure' || event.kind === 'due' ||
        event.kind === 'expired') {
      this.#update(this.#state);
    }
  }
}

const refusals: Partial<Record<GroupError, CallEnd>> = {
  unavailable: 'unavailable', rateLimited: 'tooManyTries', limitReached: 'full', conflict: 'otherDevice',
};
