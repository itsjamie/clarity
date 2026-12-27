import type { ChannelMessage, FileRequest, GroupSnapshot, ReplyTarget } from '@/generated/protocol';
import { MOMENT } from '@/hooks/use-lasting';
import { deviceName } from '@/lib/identity/device-name';
import { identityStore } from '@/lib/presence/presence-service';
import { accountOf, parseAccount, selectAccount, storedAccount, type Account, type AccountSelection, type LocalIdentity } from './account-machine';
import { callTarget, type Call } from './call-state';
import { loadChannels, saveChannels } from './channel-choices';
import { accessChanged, conversationKey, onLatest, sameConversation, unchanged, type ChannelState, type Conversation, type Shown, type Step } from './channel-machine';
import type { Outcome } from './command-outcome';
import type { Connection } from './connection-machine';
import { redeemDeviceLink } from './device-link';
import { draftOf, draftsAfter, recordingsLost, retainDrafts, type DraftEvent, type Drafts } from './drafts-machine';
import { fileProblem, isVideo, replaceable, uploadOf, type Intent, type PickEvent } from './file-machine';
import { transferFile, TransferError } from './file-transfer';
import { GroupMedia } from './group-media';
import { GroupsClient } from './groups-client';
import type { Signer } from './hello';
import { Pictures } from './pictures';
import { showMe } from '../visibility';
import type { LocalCommand, Notice } from './groups-machine';
import { newsTransition, noNews, withoutNews, type News, type NewsEvent } from './news-machine';
import { arrival, groupOf, nowhere, placeTransition, type Place, type PlaceEvent, type Places } from './place-machine';
import { VoicePlayer } from './player';
import { Playing } from './playing';
import { checkPrimaryKey, primaryKeyTransition, type PrimaryKey } from './primary-key-machine';
import { Progress } from './progress';
import { readVideo } from './read-video';
import { ScreenRecorder } from './screen-recorder';
import { voiceAvailable, type VoiceTarget } from './voice-session-machine';

/** Something that went wrong with no control left on screen to show it. */
export type Alert =
  | { kind: 'failed'; command: LocalCommand; outcome: Exclude<Outcome, { kind: 'done' }> }
  | { kind: 'unsaved' };

/** Where someone was reading: a message, and how far it stood below the top of
 * the list. */
export interface Position { messageId: string; offset: number }

/** What the app renders from. Every field comes from one machine. */
export interface GroupsView {
  account: Account;
  connection: Connection;
  /** The last confirmed groups and DMs. It survives requests and reconnects. A
   * message that someone sees arrive is not unread here. */
  roster: GroupSnapshot[];
  /** False until the server confirmed a roster, so an empty one means none. */
  known: boolean;
  canCreate: boolean;
  /** The server links devices with a code. */
  links: boolean;
  /** A private reply for the pane that asked for it. */
  notice: Notice;
  chat: ChannelState;
  call: Call;
  /** The channel of a call that failed, while it can still be joined. */
  again?: VoiceTarget;
  places: Places;
  /** Only a selected voice channel matching this call shows its live controls. */
  atCall: boolean;
  /** The group or DM that the current place belongs to. A call that was lost still
   * belongs to its channel, so nothing moves while someone reads why. */
  groupId?: string;
  alert?: Alert;
}

const none = { kind: 'none' } as const;

/** Has the browser ask before it closes the page or loads it again. */
const ask = (event: BeforeUnloadEvent) => event.preventDefault();

/** Whether the server has a small picture for this message. */
const hasPicture = ({ attachment, media }: ChannelMessage) =>
  attachment?.type === 'available' || (media?.type === 'available' && media.poster);

/** Changes that take a place away because the user asked for it. */
const ownChanges: LocalCommand['type'][] = ['leave', 'delete', 'deleteChannel', 'block', 'endDirect', 'eraseArchive', 'dismissDirect'];

/**
 * Groups for the whole tab: the selected account with its connection, call,
 * place and drafts. It is created above the routes, so moving around never ends
 * any of them. It connects only while the shell is on screen. A room takes over
 * the sound and the screen, so leaving the shell ends the call and disconnects,
 * while the place, the drafts and the last roster wait in memory. An upload goes
 * on until it is done, canceled or no longer allowed. Another account or
 * identity starts from nothing.
 */
export class GroupsSession {
  readonly media = new GroupMedia();
  /** The small pictures of messages. The server moves two files at once for
   * each account. */
  readonly pictures = new Pictures({
    fetch: (at, messageId, signal) => this.#move({ ...at, action: { type: 'fetch', messageId, preview: true } }, { kind: 'preview' }, signal),
    free: () => this.#moving < 2 && this.#client.connection.kind === 'online',
  });
  /** How far the files are that someone moves. */
  readonly progress = new Progress();
  readonly playing = new Playing();
  /** The one video whose file is in memory. */
  readonly watched = new Playing();
  readonly recorder = new ScreenRecorder({
    media: this.media,
    most: at => this.#videos(at),
    tell: (at, event) => this.draft(at, { kind: 'file', event }),
  });
  readonly player = new VoicePlayer({
    fetch: (messageId, { at, media: { name, size } }, signal) =>
      this.transfer({ ...at, action: { type: 'fetch', messageId, preview: false } }, { kind: 'download', format: 'voice', name, size }, signal),
    output: () => this.media.preferences.output,
    playing: this.playing,
  });
  #identity?: LocalIdentity;
  #selection: AccountSelection = { kind: 'own' };
  #primary: PrimaryKey = { kind: 'checking' };
  #client = this.#create();
  #places: Places = nowhere;
  #drafts: Drafts = {};
  readonly #uploads = new Map<string, AbortController>();
  /** How many files someone moves right now. */
  #moving = 0;
  /** Conversations that were not read to their end. */
  readonly #positions = new Map<string, Position>();
  #news: News = noNews;
  #newsTicket = 0;
  #newsTimer?: number;
  /** The last answer of `#lists`. The same groups stay the same object, so that
   * nothing draws them again. */
  #listed?: { groups: GroupSnapshot[]; news: News; lists: GroupSnapshot[] };
  #alert?: Alert;
  /** Whether the shell and, inside it, the groups page are on screen. */
  #entered = false;
  #watched = false;
  /** The last groups that the server confirmed. They outlive a connection that
   * failed, to tell which drafts lost their conversation. */
  #confirmed: GroupSnapshot[] = [];
  /** What the last change left behind, to notice the next one. */
  #call: Call = none;
  #lastCall?: VoiceTarget;
  #page?: object;
  #pages: GroupsClient['pages'] = [];
  #connection?: object;
  // Unique in this browser history across reloads, and it says nothing.
  #visit = Date.now();
  #view = this.#compose();
  readonly #listeners = new Set<() => void>();

  #create(actingFor?: string): GroupsClient {
    const client: GroupsClient = new GroupsClient({
      actingFor, media: this.media,
      stepped: step => { if (client === this.#client) this.#step(step); },
    });
    client.subscribe(() => { if (client === this.#client) this.#changed(); });
    return client;
  }

  getSnapshot = () => this.#view;
  getDrafts = () => this.#drafts;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  #compose(): GroupsView {
    const { state, connection, roster, chat, call } = this.#client;
    const again = call.kind === 'failed' && this.#lastCall && voiceAvailable(roster?.groups ?? [], this.#lastCall)
      ? this.#lastCall : undefined;
    const { place } = this.#places;
    const target = callTarget(call) ?? again ?? (call.kind === 'leaving' ? this.#lastCall : undefined);
    const atCall = place.kind === 'call' || (place.kind === 'voice' && sameConversation(place, target));
    const groupId = place.kind === 'call' ? target?.groupId : groupOf(place);
    return {
      account: this.#account, connection, roster: this.#lists, known: !!roster,
      canCreate: this.#account.kind === 'own' && roster?.canCreateGroup !== false, links: roster?.links === true,
      notice: state.kind === 'ready' || state.kind === 'pending' ? state.notice : none,
      chat, call, atCall, places: this.#places, ...(groupId && { groupId }), ...(again && { again }), ...(this.#alert && { alert: this.#alert }),
    };
  }

  #notify() {
    this.#view = this.#compose();
    this.#hush();
    this.#listeners.forEach(listener => listener());
  }

  /** A voice message goes on in the other channels of its group. It ends once
   * that group is not on screen. */
  #hush() {
    const at = this.player.heard?.at;
    if (at && !(this.#watched && at.groupId === this.#view.groupId)) this.player.stop();
  }

  // Connection and account

  get #account() { return accountOf(this.#identity, this.#selection, this.#primary); }
  get #accountKey() { return this.#selection.kind === 'own' ? this.#identity?.publicKey : this.#selection.primary; }
  /** The friend code that the current groups account acts as. */
  get #code() { const account = this.#account; return 'code' in account ? account.code : ''; }

  /** This device for a socket to the groups. */
  get #signer(): Signer | undefined {
    return this.#identity && { ...this.#identity, sign: payload => identityStore.sign(payload) };
  }

  /** The shell is on screen. The returned function says that it is not. */
  enter = () => {
    const suspend = () => this.#client.close();
    const hide = () => {
      suspend();
      this.#uploads.forEach(upload => upload.abort());
    };
    const restore = (event: PageTransitionEvent) => { if (event.persisted) this.retry(); };
    const wake = () => { if (document.visibilityState !== 'hidden') this.#client.wake(); };
    this.#entered = true;
    window.addEventListener('pagehide', hide);
    window.addEventListener('pageshow', restore);
    window.addEventListener('online', wake);
    document.addEventListener('visibilitychange', wake);
    const unfollow = identityStore.subscribe(this.#follow);
    this.#follow();
    this.retry();
    return () => {
      this.#entered = false;
      window.removeEventListener('pagehide', hide);
      window.removeEventListener('pageshow', restore);
      window.removeEventListener('online', wake);
      document.removeEventListener('visibilitychange', wake);
      unfollow();
      // In development React leaves and enters again at once. The connection
      // lives through that, because the server counts new ones.
      queueMicrotask(() => { if (!this.#entered) suspend(); });
    };
  };

  /** Connects, or tries again after a failure. */
  retry = () => {
    const signer = this.#signer;
    if (this.#entered && signer && 'code' in this.#account) this.#client.open(signer);
  };

  #follow = () => {
    const identity = identityStore.getSnapshot();
    const publicKey = identity.status === 'ready' ? identity.publicKeyBase64 : undefined;
    if (publicKey === this.#identity?.publicKey) return;
    this.#identity = identity.status === 'ready' ? { publicKey: identity.publicKeyBase64, code: identity.friendCode } : undefined;
    this.#selection = { kind: 'own' };
    if (publicKey) {
      try { this.#selection = parseAccount(window.localStorage.getItem(storageKey(publicKey))); } catch { /* Storage is off. */ }
    }
    this.#start();
  };

  /** Begins with nothing of the previous account. */
  #start() {
    const selection = this.#selection;
    const previous = this.#client;
    // From here on, whatever the previous client still says is ignored.
    this.#client = this.#create(selection.kind === 'own' ? undefined : selection.primary);
    previous.close();
    const account = this.#accountKey;
    this.media.forget(account);
    this.recorder.forget();
    this.#places = placeTransition(this.#places, account ? { kind: 'restore', channels: loadChannels(account) } : { kind: 'clear' });
    this.#keep({});
    this.player.stop();
    this.#confirmed = [];
    this.#positions.clear();
    this.#lastCall = undefined;
    this.#alert = undefined;
    this.#primary = { kind: 'checking' };
    if (selection.kind !== 'own') {
      void checkPrimaryKey(selection.primary).then(result => {
        if (selection !== this.#selection) return;
        this.#primary = primaryKeyTransition(this.#primary, result);
        this.retry();
        this.#changed();
      });
    }
    this.retry();
    this.#changed();
  }

  /** Acts as the account of another primary key. False if it cannot be a key. */
  select = (kind: 'linked' | 'recovered', primary: string) => {
    const next = selectAccount(this.#selection, { kind, primary });
    if (next === this.#selection) return false;
    this.#choose(next);
    return true;
  };

  /** Goes back to the account of this device. */
  selectOwn = () => this.#choose({ kind: 'own' });

  #choose(selection: AccountSelection) {
    this.#selection = selection;
    this.#start();
    this.#store();
  }

  #store() {
    if (!this.#identity) return;
    try {
      const key = storageKey(this.#identity.publicKey);
      const text = storedAccount(this.#selection);
      if (text === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, text);
    } catch {
      this.#alert = { kind: 'unsaved' };
      this.#notify();
    }
  }

  // What follows from each change of the client

  #step({ prior, next, response }: Step) {
    const before = this.#confirmed;
    if (next.kind !== 'ready' && next.kind !== 'pending') return;
    if (next.notice.kind === 'devices' && this.#selection.kind === 'linked') {
      this.#selection = selectAccount(this.#selection, { kind: 'managed' });
      this.#store();
    }
    if (next.groups === before) return;
    this.#confirmed = next.groups;
    const answered = prior.kind === 'pending' && response?.requestId === prior.requestId ? prior.command : undefined;
    const own = answered && ownChanges.includes(answered.type);
    const call = !own && this.#view.atCall ? this.#lastCall : undefined;
    this.#place({ kind: 'roster', groups: next.groups, code: this.#code, shown: this.#watched && !own, call });
    const drafts = this.#drafts;
    this.#keep(retainDrafts(drafts, at => !accessChanged(before, next.groups, at)));
    for (const { at, file } of recordingsLost(drafts, this.#drafts)) this.recorder.show(at, file);
    const { heard } = this.player;
    if (heard && accessChanged(before, next.groups, heard.at)) this.player.stop();
    if (!answered || !('seen' in answered) || !answered.seen) return;
    const added = next.groups.find(group => !group.direct && !before.some(({ id }) => id === group.id));
    if (added) this.appear(added.id);
  }

  /** Shows this device to the members of a new group, wherever its user is by
   * now. The app says so if that did not work. */
  appear = (groupId: string) => {
    const client = this.#client;
    const command = showMe(groupId, true);
    // The step that brought the group has to end first.
    queueMicrotask(() => void client.send(command).then(outcome => { if (client === this.#client) this.report(command, outcome); }));
  };

  #changed() {
    const { state, chat, call, connection } = this.#client;
    if (state.kind === 'recovered') return void this.select('recovered', state.publicKey);
    if (chat.kind === 'page' && chat.page !== this.#page) {
      this.#page = chat.page;
      // A history already in memory can predate a reply chosen in search.
      // Only a new page can permanently retire a reply or an edit.
      if (!this.#pages.includes(chat.page)) {
        this.#keep(draftsAfter(this.#drafts, chat.query, { kind: 'page', shown: chat }));
      }
      if (this.#lost(chat)) this.player.stop();
    }
    const { pages } = this.#client;
    if (pages.length !== this.#pages.length || pages.some((page, index) => page !== this.#pages[index])) {
      this.#pages = pages;
      this.pictures.keep(new Set(pages.flatMap(({ messages }) => messages.filter(hasPicture).map(({ id }) => id))));
    }
    if (connection !== this.#connection) {
      this.#connection = connection;
      this.pictures.resume();
    }
    this.#lastCall = callTarget(call) ?? this.#lastCall;
    if (call.kind === 'none' && this.#call.kind !== 'none') this.#returnFromCall();
    this.#call = call;
    this.#hear({ kind: 'changed', reading: this.#reading, ticket: ++this.#newsTicket });
    this.#notify();
  }

  /** Whether this page tells that the voice message someone hears was deleted,
   * or that its file has expired. */
  #lost(shown: Shown) {
    const { heard } = this.player;
    if (!heard || !sameConversation(shown.query, heard.at)) return false;
    const now = shown.page.messages.find(({ id }) => id === heard.id);
    if (now) return now.media?.type !== 'available';
    const before = this.#pages.flatMap(({ messages }) => messages).find(({ id }) => id === heard.id);
    return !!before && !unchanged(before, shown);
  }

  // News

  /** The conversation whose end someone looks at right now. */
  get #reading() {
    const { chat } = this.#client;
    if (chat.kind !== 'page' || !onLatest(chat.query) || chat.read.kind === 'manual' || !this.#client.attends(chat.query) ||
        this.#positions.has(conversationKey(chat.query)) || document.visibilityState !== 'visible' || !document.hasFocus()) return;
    const { groupId, channelId } = chat.query;
    const channel = this.#groups.find(group => group.id === groupId)?.channels.find(item => item.id === channelId);
    return { at: { groupId, channelId }, unread: channel?.unread ?? 0 };
  }

  #hear(event: NewsEvent) {
    const before = this.#news;
    this.#news = newsTransition(before, event);
    if (this.#news === before) return;
    window.clearTimeout(this.#newsTimer);
    if (this.#news.kind !== 'arriving') return;
    const { ticket } = this.#news;
    this.#newsTimer = window.setTimeout(() => {
      this.#hear({ kind: 'late', ticket });
      this.#notify();
    }, MOMENT);
  }

  /** The groups as lists show them. */
  get #lists() {
    const groups = this.#groups;
    if (this.#listed?.groups !== groups || this.#listed.news !== this.#news) {
      this.#listed = { groups, news: this.#news, lists: withoutNews(groups, this.#news) };
    }
    return this.#listed.lists;
  }

  // Places

  #place(event: PlaceEvent) {
    const { channels } = this.#places;
    this.#places = placeTransition(this.#places, event);
    if (this.#accountKey && channels !== this.#places.channels) saveChannels(this.#accountKey, channels, this.#places.channels);
  }
  get #groups() { return this.#client.roster?.groups ?? []; }

  #returnFromCall() {
    this.#place({ kind: 'callOver', ...this.#lastCall, groups: this.#groups, code: this.#code });
  }

  /** Goes to a place, or to the default one, and returns the number of the
   * visit for the browser history. Whoever put an invitation off meant that, so
   * only its own visit leads back to it. */
  go = (place?: Place) => {
    const visit = ++this.#visit;
    const { place: last } = this.#places;
    const target = place ?? (last.kind === 'none' || last.kind === 'invitation' ? arrival(this.#places, this.#groups) : last);
    const call = target.kind === 'call' && (callTarget(this.#client.call) ?? this.#view.again);
    this.#place({ kind: 'go', place: call ? { kind: 'voice', ...call } : target, visit, groups: this.#groups, code: this.#code });
    if (this.#places.place.kind === 'call' && this.#client.call.kind === 'none') this.#returnFromCall();
    this.#notify();
    return visit;
  };

  /** Shows an earlier visit again. False when this tab does not know it. */
  revisit = (visit: number) => {
    if (!(visit in this.#places.visits)) return false;
    const before = this.#places;
    this.#place({ kind: 'visit', visit, groups: this.#groups, code: this.#code });
    if (this.#places.place.kind === 'call' && this.#client.call.kind === 'none') this.#returnFromCall();
    if (this.#places !== before) this.#notify();
    return true;
  };

  /** The groups page is on screen, so losing its place needs a word. */
  watch = () => {
    this.#watched = true;
    return () => {
      this.#watched = false;
      // In development React leaves and enters again at once.
      queueMicrotask(() => this.#hush());
    };
  };

  dismissLoss = () => {
    this.#place({ kind: 'dismiss' });
    this.#notify();
  };

  // Commands

  send = (command: LocalCommand): Promise<Outcome> => {
    if (command.type === 'redeemDeviceLink') return this.#link(command.code);
    // The server cuts off two people who block each other during a call. The
    // reply would be lost with the connection, so leave first.
    if (command.type === 'block' &&
        this.media.getSnapshot()?.snapshot.participants.some(person => person.name === command.code)) this.leaveCall();
    return this.#client.send(command);
  };

  /** Goes on with the groups of the device that shows this code. Until the
   * server agrees, everything stays as it is. A new browser gets its profile
   * without a question, and its name from the answer, because this is the same
   * person. */
  async #link(code: string): Promise<Outcome> {
    await identityStore.load();
    if (identityStore.getSnapshot().status === 'absent') {
      try {
        await identityStore.create();
      } catch {
        return { kind: 'unsent', reason: 'noProfile' };
      }
    }
    const signer = this.#signer;
    if (!signer) return { kind: 'unsent', reason: 'noProfile' };
    const name = await deviceName(identityStore.getSnapshot().deviceLabel);
    const end = await redeemDeviceLink(signer, { type: 'redeemDeviceLink', code, ...(name && { name }) });
    if (end.kind === 'failed') return end.outcome;
    // Another profile took over in the meantime, and the code was not for it.
    if (signer.publicKey !== this.#identity?.publicKey) return { kind: 'unsent', reason: 'stale' };
    if (!identityStore.getSnapshot().displayName) identityStore.setDisplayName(end.name ?? '');
    // Someone who lost the access to this account and has it back stays there.
    const selection = this.#selection;
    if (selection.kind !== 'own' && selection.primary === end.publicKey) this.retry();
    else if (!this.select('linked', end.publicKey)) return { kind: 'unconfirmed' };
    return { kind: 'done' };
  }

  /** Hears of a command whose own control is no longer on screen. The app shows
   * a failure, and forgets a code that nobody looks at anymore. A private list
   * that did not come changed nothing, so it needs no word. */
  report = (command: LocalCommand, outcome: Outcome) => {
    if (outcome.kind === 'done') {
      if (command.type === 'createInvite' || command.type === 'issueRecovery' || command.type === 'issueDeviceLink') this.dismissNotice();
      return;
    }
    if (command.type === 'listBlocks' || command.type === 'listDevices') return;
    this.#alert = { kind: 'failed', command, outcome };
    this.#notify();
  };

  dismissAlert = () => {
    this.#alert = undefined;
    this.#notify();
  };

  dismissNotice = () => this.#client.dismiss();

  // Calls

  /** The call itself tells how joining goes. Only a join that never left this
   * browser needs a word elsewhere. */
  join = (target: VoiceTarget) => {
    const command = { type: 'joinVoice', groupId: target.groupId, channelId: target.channelId } as const;
    void this.#client.join(command).then(outcome => {
      if (outcome.kind === 'unsent' && outcome.reason !== 'withdrawn') this.report(command, outcome);
    });
  };
  /** Leaves the call, or dismisses what is left of a failed one. */
  leaveCall = () => this.#client.leaveVoice();

  // Messages and drafts

  attend = (target: Conversation) => this.#client.attend(target);
  openArchive: GroupsClient['openConversation'] = target => this.#client.openConversation(target);
  turn: GroupsClient['turn'] = query => this.#client.turn(query);
  older = () => this.#client.older();
  look: GroupsClient['look'] = (target, sight) => this.#client.look(target, sight);
  retryRead = () => this.#client.retryRead();

  /** Drafts have their own snapshot, so typing redraws only the conversation. */
  draft = (at: Conversation, event: DraftEvent) => {
    const before = this.#drafts;
    this.#keep(draftsAfter(before, at, event));
    if (this.#drafts !== before) this.#listeners.forEach(listener => listener());
  };

  #keep(drafts: Drafts) {
    this.#drafts = drafts;
    const files = Object.values(drafts).map(({ file }) => file);
    const sending = new Set(files.flatMap(file => file.kind === 'sending' ? [file.nonce] : []));
    for (const [nonce, upload] of this.#uploads) if (!sending.has(nonce)) upload.abort();
    // A recording exists only here, and an upload ends with the page.
    if (files.every(replaceable)) window.removeEventListener('beforeunload', ask);
    else window.addEventListener('beforeunload', ask);
  }

  /** Sends what is in the composer, with friend codes for names, and empties it.
   * A GIF goes by itself and leaves the text there. */
  post = (at: Conversation, body: string, replyTo?: ReplyTarget, kind: 'submit' | 'gif' = 'submit') => {
    const nonce = crypto.randomUUID();
    const post = { type: 'postMessage', groupId: at.groupId, channelId: at.channelId, body, nonce, replyTo } as const;
    this.draft(at, { kind, post, at: Math.floor(Date.now() / 1000) });
    this.#deliver(at, nonce);
  };

  /** Sends an unsent post again, under its own nonce. */
  postAgain = (at: Conversation, nonce: string) => {
    this.draft(at, { kind: 'again', nonce });
    this.#deliver(at, nonce);
  };

  #deliver(at: Conversation, nonce: string) {
    const item = draftOf(this.#drafts, at).outbox.find(entry => entry.post.nonce === nonce);
    if (item?.kind !== 'sending') return;
    const client = this.#client;
    void client.send(item.post).then(outcome => {
      if (client === this.#client) this.draft(at, { kind: 'sent', nonce, outcome });
    });
  }

  /** Saves the message that is being edited. */
  saveEdit = (at: Conversation) => {
    const { editor } = draftOf(this.#drafts, at);
    if (editor.kind !== 'editing') return;
    const { original, body } = editor;
    const client = this.#client;
    this.draft(at, { kind: 'editor', event: { kind: 'submit' } });
    void client.send({
      type: 'editMessage', groupId: at.groupId, channelId: at.channelId, messageId: original.id, revision: original.revision!, body,
    }).then(outcome => {
      if (client === this.#client) this.draft(at, { kind: 'editor', event: { kind: 'settle', original, outcome } });
    });
  };

  /** Where to continue reading. Nothing means at the end. */
  position = (at: Conversation) => this.#positions.get(conversationKey(at));
  remember = (at: Conversation, position?: Position) => {
    if (position) this.#positions.set(conversationKey(at), position);
    else this.#positions.delete(conversationKey(at));
  };

  // Files

  /** Moves one file that someone wants to share, see, hear or save. `progress`
   * tells how far it is. */
  transfer = (request: FileRequest, intent: Intent, signal: AbortSignal, parts?: Blob[]) => {
    const id = 'nonce' in request.action ? request.action.nonce : request.action.messageId;
    this.#moving++;
    return this.#move(request, intent, signal, parts, share => this.progress.tell(id, share)).finally(() => {
      this.#moving--;
      this.progress.tell(id);
      this.pictures.resume();
    });
  };

  /** Uses a socket of its own, as the current account. */
  #move(request: FileRequest, intent: Intent, signal: AbortSignal, parts?: Blob[], progress?: (share: number) => void) {
    const account = this.#account;
    const signer = this.#signer;
    if (!signer || !('code' in account)) return Promise.reject(new TransferError('unavailable'));
    const primary = 'primary' in account ? account.primary : undefined;
    return transferFile({ ...signer, primary }, request, intent, signal, parts, progress);
  }

  /** The most bytes of a video that the server takes in a conversation. */
  #videos({ groupId }: Conversation) { return this.#groups.find(({ id }) => id === groupId)?.media?.size ?? 0; }

  /** Takes a file that someone picked, pasted or dropped, for the next message. */
  choose = (at: Conversation, file: File) => {
    const nonce = crypto.randomUUID();
    const tell = (event: PickEvent) => this.draft(at, { kind: 'file', event });
    const error = fileProblem(file, this.#videos(at));
    if (error) return tell({ kind: 'refuse', nonce, error });
    if (!isVideo(file.name)) return tell({ kind: 'select', file, nonce });
    tell({ kind: 'read', file, nonce });
    void readVideo(file, file.name).then(video => tell({ kind: 'known', nonce, video }));
  };

  /** Makes room for a voice message in a draft. Nobody in a call hears it, and
   * nothing else plays meanwhile. */
  record = (at: Conversation) => {
    this.media.getSnapshot()?.engine.mute(true);
    this.playing.stop();
    this.draft(at, { kind: 'file', event: { kind: 'record', of: 'voice', nonce: crypto.randomUUID() } });
  };

  /** Shares the chosen file. A voice message or a video can answer a message. */
  upload = ({ groupId, channelId }: Conversation, replyTo?: ReplyTarget) => {
    const at = { groupId, channelId };
    const tell = (event: PickEvent) => this.draft(at, { kind: 'file', event });
    tell({ kind: 'send', replyTo });
    const { file } = draftOf(this.#drafts, at);
    if (file.kind !== 'sending' || this.#uploads.has(file.nonce)) return;
    const { nonce } = file;
    const { action, parts } = uploadOf(file);
    const cancel = new AbortController();
    this.#uploads.set(nonce, cancel);
    const client = this.#client;
    void this.transfer({ ...at, action }, { kind: 'upload', nonce }, cancel.signal, parts).then(() => {
      tell({ kind: 'sent', nonce });
      client.uploaded(at);
    }, (error: unknown) => {
      tell({ kind: 'error', nonce, error: error instanceof Error ? error.message : 'Upload failed.', answerGone: error instanceof TransferError && error.code === 'notFound' });
    }).finally(() => this.#uploads.delete(nonce));
  };
}

function storageKey(publicKey: string) {
  return 'clarity:groups:primary:' + publicKey;
}
