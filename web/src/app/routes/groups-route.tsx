import { WATCH_LIMIT } from '@/features/voice/share-view-machine';
import { createPortal } from 'react-dom';
import { useOutletContext } from 'react-router-dom';
import type { ShellOutletContext } from './shell-route';
import { createContext, useCallback, useContext, useEffect, useReducer, useRef, useState, useSyncExternalStore, type FormEvent } from 'react';
import { micTestTransition } from '@/features/groups/mic-test-machine';
import { measureMicrophone } from '@/features/groups/mic-test';
import type { VoiceEngine, VoicePreferences, VoiceSnapshot } from '@/features/voice/voice-engine';
import type { VoiceSession } from '@/features/groups/voice-session-machine';
import type { ChannelMessage, Reaction, GroupCommand, GroupError, GroupSnapshot, IceConfiguration } from '@/generated/protocol';
import { useSessionState } from '@/hooks/use-session-state';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { contactsStore, identityStore } from '@/lib/presence/presence-service';
import { MessageFile, ShareFile } from '@/features/groups/channel-files';
import { FileContext } from '@/features/groups/file-transfer';
import { GroupsClient } from '@/features/groups/groups-client';
import { mediaTransition, type MediaState } from '@/features/groups/media-machine';
import { hasMembership } from '@/features/groups/groups-machine';
import { anchor, attention, countLabel, mentionToken, recipients } from '@/features/groups/notifications';
import { readPoint } from '@/features/groups/read-boundary';
import { entryTransition } from '@/features/groups/entry-machine';
import { activeConversation, backgroundRead, draftTransition, reactionCommand, chooseReply, resolveReply, editTransition, searchTerm, messageTooLong, validMessage, type ChannelState, type Editor, type EditorEvent } from '@/features/groups/channel-machine';
import { parseAccount, selectAccount, storedAccount, type AccountSelection } from '@/features/groups/account-machine';
import { checkPrimaryKey, primaryKeyTransition } from '@/features/groups/primary-key-machine';
import { normalizeFriendCode } from '@/lib/identity/friend-code';
import '@/styles/groups.css';

const errors: Record<GroupError | 'connection' | 'accessChanged', string> = {
  invalid: 'Check the name or invitation and try again.',
  forbidden: 'You do not have permission to make this change. Check your access with the group owner.',
  notFound: 'This item is no longer available. Refresh your groups.',
  conflict: 'This change conflicts with the current group. Refresh and try again.',
  limitReached: 'The server limit has been reached.',
  invalidInvite: 'This invitation is invalid, expired or revoked.',
  unavailable: 'The group service is unavailable. Try again later.',
  rateLimited: 'Too many requests. Wait a moment before retrying.',
  accessChanged: 'Your access changed. Voice stopped. Reconnect to refresh your groups.',
  connection: 'Could not connect to Groups. Check your connection and whether the server has Groups enabled. Reconnect to check any pending changes.',
};

const accent = 'shell-button shell-button--accent';
const ghost = 'shell-button shell-button--ghost';
const danger = 'shell-button shell-button--danger-ghost';
type Send = (command: GroupCommand) => void;

// Disabling the page takes focus from a field being typed in. These leave
// every text field alone, so only the buttons wait for them.
const typingContinues: GroupCommand['type'][] = ['list', 'history', 'searchMessages', 'markRead', 'postMessage',
  'editMessage', 'deleteMessage', 'setReaction', 'setNotifications', 'setPresence',
  'refreshVoice', 'joinVoice', 'leaveVoice'];

export function GroupsRoute() {
  const identity = useSessionState(identityStore);
  if (identity.status !== 'ready') return <p>Groups requires a device identity.</p>;
  return (
    <Groups key={identity.publicKeyBase64} publicKey={identity.publicKeyBase64} code={identity.friendCode} />
  );
}

interface LocalIdentity { publicKey: string; code: string }

function Groups({ publicKey, code }: LocalIdentity) {
  const storageKey = 'clarity:groups:primary:' + publicKey;
  const [selection, setSelection] = useState(() => {
    try { return parseAccount(window.localStorage.getItem(storageKey)); }
    catch { return parseAccount(null); }
  });
  function select(key: string, controller = false) {
    const next = selectAccount(selection, { kind: controller ? 'recovered' : 'linked', primary: key });
    if (next === selection) {
      window.alert('Enter the full public key from your primary device.');
      return false;
    }
    store(next);
    return true;
  }
  function store(next: AccountSelection) {
    setSelection(next);
    try {
      const text = storedAccount(next);
      if (text === null) window.localStorage.removeItem(storageKey);
      else window.localStorage.setItem(storageKey, text);
    } catch {
      window.alert('This browser could not save the account selection. Keep the original group public key and check the selected account after reloading.');
    }
  }
  if (selection.kind !== 'own') {
    const { kind: mode, primary } = selection;
    return (
      <>
        <div className="groups-row">
          <span>{mode === 'linked' ? 'Using a linked identity for Groups only' : 'Recovered group identity'}</span>
          <button className={ghost} onClick={() => store(selectAccount(selection, { kind: 'own' }))}>Use this device instead</button>
        </div>
        <LinkedGroups key={mode + primary} publicKey={publicKey} code={code} primary={primary} mode={mode} />
      </>
    );
  }
  return <GroupSession publicKey={publicKey} code={code} account={{ kind: 'local', select }} />;
}

function LinkedGroups({ publicKey, code, primary, mode }: LocalIdentity & { primary: string; mode: 'linked' | 'recovered' }) {
  // The parent keys this component by the primary key.
  const [key, settle] = useReducer(primaryKeyTransition, { kind: 'checking' });
  useEffect(() => {
    let current = true;
    void checkPrimaryKey(primary).then(next => { if (current) settle(next); });
    return () => { current = false; };
  }, [primary]);
  if (key.kind === 'checking') return <p role="status">Checking primary key…</p>;
  if (key.kind === 'invalid') return <p role="alert">Invalid primary public key. Switch back and check the key.</p>;
  return <GroupSession publicKey={publicKey} code={code} account={{ kind: mode, primary, resolved: key.code }} />;
}

type Account =
  | { kind: 'local'; select: (key: string, controller?: boolean) => boolean }
  | { kind: 'linked' | 'recovered'; primary: string; resolved: string };

function GroupSession({ publicKey, code, account }: LocalIdentity & { account: Account }) {
  const sidebar = useOutletContext<ShellOutletContext | null>()?.sidebar;
  const [media] = useState(() => new GroupMedia());
  const [client] = useState(() => new GroupsClient(account.kind === 'local' ? undefined : account.primary, media));
  const state = useSessionState(client);
  const recovery = useSyncExternalStore(listener => client.subscribe(listener), () => client.recovery);
  const chat = useSyncExternalStore(listener => client.subscribe(listener), () => client.chat);
  // Disabling a control drops its focus, so never for an automatic read.
  const busy = state.kind === 'pending' && !backgroundRead(state, chat);
  const snapshots = state.kind === 'ready' || state.kind === 'pending' ? state.groups : [];
  const groups = snapshots.filter(group => !group.direct);
  const directs = snapshots.filter(group => group.direct);
  const peers = new Set(directs.flatMap(group => group.direct && group.direct.state !== 'archived' ? [group.direct.peer] : []));
  const member = hasMembership(snapshots);
  const notifications = attention(snapshots);
  const recovering = recovery.kind !== 'inactive';
  const accountCode = account.kind === 'local' ? code : account.resolved;
  const voice = useSyncExternalStore(listener => client.subscribe(listener), () => client.voice);
  useEffect(() => {
    if (state.kind === 'recovered' && account.kind === 'local') account.select(state.publicKey, true);
  }, [state, account]);
  const connect = useCallback(() => client.connect({
    publicKeyBase64: publicKey, friendCode: code, sign: payload => identityStore.sign(payload),
  }), [client, publicKey, code]);
  useEffect(() => {
    connect();
    const hide = () => client.close();
    const restore = (event: PageTransitionEvent) => { if (event.persisted) connect(); };
    window.addEventListener('pagehide', hide);
    window.addEventListener('pageshow', restore);
    return () => {
      window.removeEventListener('pagehide', hide);
      window.removeEventListener('pageshow', restore);
      client.close();
    };
  }, [client, connect]);

  return (
    <div className="shell-page groups">
      <h1>Private groups</h1>
      {account.kind !== 'local' && <p>Primary identity · {account.resolved}</p>}
      <p className="shell-page__lede">
        Join with an invitation from a friend. Groups and channels stay on this server.
        Keep this device’s key to keep your membership.
      </p>
      <details>
        <summary>Server setup</summary>
        <p>To enable groups, the server operator sets GROUPS_CREATOR_KEY to the public key of the person who can create groups.</p>
        <CopyValue label="Your public key" value={publicKey} />
      </details>
      {recovering && (
        <section className="shell-panel groups-voice" aria-label="Voice recovery">
          <strong role="status">Reconnecting voice…</strong>
          <p>Microphone off. Retrying for up to one minute. You will rejoin muted.</p>
          <button className={danger} onClick={client.leaveVoice}>Leave voice</button>
        </section>
      )}
      {state.kind === 'failed' ? !recovering && (
        <section className="shell-panel">
          <p role="alert">{errors[state.error]}</p>
          <button className={accent} onClick={connect}>Reconnect</button>
        </section>
      ) : state.kind === 'ready' || state.kind === 'pending' ? (
        <FileContext.Provider value={{ publicKey, code, primary: account.kind === 'local' ? undefined : account.primary,
          sign: payload => identityStore.sign(payload), uploaded: client.uploaded }}>
        {sidebar && snapshots.length > 0 && createPortal(
          <GroupShortcuts groups={snapshots} media={media} voice={voice} code={accountCode}
            chat={chat} busy={busy} send={client.send} />, sidebar)}
        {!recovering && <VoicePanel media={media} voice={voice} groups={state.groups} leave={client.leaveVoice} />}
        {notifications.length > 0 && (
          <nav className="shell-panel groups-attention" aria-label="Conversation notifications">
            <strong>New activity</strong>
            {notifications.map(item => (
              <a key={item.anchor} href={'#' + item.anchor}>{item.label} · {item.badge}</a>
            ))}
          </nav>
        )}
        <Refused.Provider value={state.kind === 'ready' && state.notice.kind === 'error'}>
        <Idle.Provider value={state.kind === 'ready'}>
        <fieldset
          disabled={state.kind === 'pending' && !typingContinues.includes(state.command.type)}
          aria-busy={busy}
          onSubmitCapture={event => {
            if (busy) {
              event.preventDefault();
              event.stopPropagation();
            }
          }}
        >
          {account.kind !== 'linked' && (
            <details className="shell-panel">
              <summary>Account recovery</summary>
              {member && <>
                <p>Keep a one-time code and the group account public key offline. Anyone with the code can take control of all your groups and DMs.</p>
                <CopyValue label="Group account public key" value={account.kind === 'local' ? publicKey : account.primary} />
                <button disabled={busy} className={ghost} onClick={() => {
                  if (window.confirm('Replace any previous recovery code? Save the new code offline immediately.')) {
                    client.send({ type: 'issueRecovery' });
                  }
                }}>Create recovery code</button>
                {state.notice.kind === 'recovery' && <>
                  <CopyValue label="One-time recovery code" value={state.notice.token} />
                  <p>Save this code now. Clear your clipboard after copying. You cannot view it again after hiding it.</p>
                  <button disabled={busy} className={ghost} onClick={client.dismiss}>Hide recovery code</button>
                </>}
              </>}
              {account.kind === 'local' && <>
                <p>Recovering replaces the old primary, revokes linked access and cancels outstanding group invitations you issued. Contacts, presence and guest rooms stay separate.</p>
                <p>If you lose the response, open Linked devices and enter the saved group account public key. Select the option for a previously recovered account.</p>
                <Entry busy={busy} label="Recovery code" action="Recover groups" secret onSubmit={token => {
                  // Clear this secret when the user declines.
                  if (!window.confirm('Use this one-time code to replace the primary device and revoke its links and invitations?')) return 'finished';
                  client.send({ type: 'recover', token });
                }} />
              </>}
              {account.kind === 'recovered' && <p>Save the group account public key to return to this account. Create a new recovery code and authorize your other devices again.</p>}
            </details>
          )}
          {account.kind !== 'linked' && (
            <details className="shell-panel">
              <summary>Linked devices</summary>
              <p>Use the public keys shown here on your own devices. Contacts and guest rooms stay separate.</p>
              <CopyValue label="This device public key" value={publicKey} />
              {account.kind === 'recovered' && <CopyValue label="Primary public key for linking" value={account.primary} />}
              {member ? (
                <>
                  <h3>On your primary device</h3>
                  <p>Check the entire new key on the second device first. An authorized device can read and send DMs and act as you in all your groups, including as owner.</p>
                  <Entry busy={busy} label="New device public key" action="Authorize device" onSubmit={key => {
                    if (!window.confirm('Grant this device access to all your groups, roles and DMs? Verify its full key first.\n\n' + key)) return 'kept';
                    client.send({ type: 'linkDevice', publicKey: key });
                  }} />
                </>
              ) : <p>Join or create a group before authorizing other devices.</p>}
              <button disabled={busy} className={ghost} onClick={() => client.send({ type: 'listDevices' })}>Review devices</button>
              {state.notice.kind === 'devices' && (
                <>
                  <p role="status">Authorized devices ({state.notice.publicKeys.length})</p>
                  {state.notice.publicKeys.map(key => (
                    <div key={key} className="groups-row">
                      <code style={{ overflowWrap: 'anywhere' }}>{key}</code>
                      <button disabled={busy} className={danger} onClick={() => {
                        if (window.confirm('Revoke this device’s access to your groups and DMs?\n\n' + key)) {
                          client.send({ type: 'revokeDevice', publicKey: key });
                        }
                      }}>Revoke device</button>
                    </div>
                  ))}
                </>
              )}
              {account.kind === 'local' && <>
              <h3>On your second device</h3>
              <p>After authorization, paste the primary device’s public key to use its groups in this browser.</p>
              <Entry busy={busy} label="Primary public key" action="Use linked identity" onSubmit={(key, data) => account.select(key, data.has('controller')) ? 'finished' : 'kept'}>
                <label><input type="checkbox" name="controller" /> I previously recovered this account on this device</label>
              </Entry>
              </>}
            </details>
          )}
          <div className="friends-grid">
            <section className="shell-panel">
              <Entry busy={busy} label="Invitation code" action="Join group" onSubmit={token => client.send({ type: 'redeem', token })} secret />
            </section>
            {account.kind === 'local' && <section className="shell-panel">
              <Entry busy={busy} label="Group name" action="Create group" onSubmit={name => client.send({ type: 'create', name })} />
              <p className="shell-panel__note">Requires the server’s creator key.</p>
            </section>}
          </div>
          <section className="shell-panel" aria-label="Personal blocks">
            <h3>Personal blocks</h3>
            <p>Blocking hides DMs, presence, friend requests and hosting updates in both directions for {accountCode}. It disconnects both people from voice and prevents sharing a voice channel. Other device identities are separate. Shared groups stay visible and guest links still work.</p>
            <p>Blocks stay in effect after you leave your last group. You can block up to 64 codes.</p>
            {member ? <Entry busy={busy} label="Friend code to block" action="Block friend" onSubmit={value => {
              const target = normalizeFriendCode(value);
              if (!target || target === accountCode) {
                window.alert('Enter another person’s friend code, such as clr-ABCD-EFGH.');
                return 'kept';
              }
              client.send({ type: 'block', code: target });
            }} /> : <p>Join a group to add blocks.</p>}
            <button disabled={busy} className={ghost} onClick={() => client.send({ type: 'listBlocks' })}>Review blocks</button>
            {state.notice.kind === 'blocks' && (
                <>
                  <p role="status">Blocked codes ({state.notice.codes.length}/64)</p>
                  {state.notice.codes.map(target => (
                    <div className="groups-row" key={target}>
                      <strong>{target}</strong>
                      <button disabled={busy} className={ghost} onClick={() => {
                        if (window.confirm('Allow presence and friend requests again for ' + target + '?')) {
                          client.send({ type: 'unblock', code: target });
                        }
                      }}>Unblock</button>
                    </div>
                  ))}
                  <button disabled={busy} className={ghost} onClick={client.dismiss}>Hide blocks</button>
                </>
              )}
          </section>
          <section className="shell-panel" aria-label="Direct messages">
            <h2>Direct messages</h2>
            {directs.length === 0 && <p>Choose Request DM next to someone in a shared group. They must accept before you can chat.</p>}
            {directs.map(group => (
              <Direct key={group.id} index={snapshots.indexOf(group)} group={group} chat={chat} closeChat={client.closeChat}
                busy={busy} code={accountCode} send={client.send} />
            ))}
          </section>
          <div className="groups-row">
            <h2>Your groups ({groups.length})</h2>
            <button disabled={busy} className={ghost} onClick={() => client.send({ type: 'list', source: 'manual' })}>Refresh</button>
          </div>
          {state.notice.kind === 'error' && (
            <div className="groups-row shell-panel groups-notice" role="alert">
              {errors[state.notice.error]}
              <button disabled={busy} className={ghost} onClick={client.dismiss}>Dismiss</button>
            </div>
          )}
          {groups.map(group => (
            <Group key={group.id} index={snapshots.indexOf(group)} peers={peers} media={media} group={group} voice={voice} recovering={recovering} chat={chat} closeChat={client.closeChat}
              busy={busy} code={accountCode} send={client.send}>
              {state.notice.kind === 'invite' && state.notice.groupId === group.id && (
                <div role="status">
                  <CopyValue label={'Invitation ' + state.notice.inviteId.slice(0, 8) + ' · share this code privately'} value={state.notice.token} />
                  <button disabled={busy} className={ghost} onClick={client.dismiss}>Hide code</button>
                </div>
              )}
            </Group>
          ))}
        </fieldset>
        </Idle.Provider>
        </Refused.Provider>
        </FileContext.Provider>
      ) : !recovering && <p role="status">Connecting to Groups…</p>}
    </div>
  );
}

function CopyValue(props: { label: string; value: string }) {
  return <CopyField key={props.value} {...props} />;
}

function CopyField({ label, value }: { label: string; value: string }) {
  const { copy, write } = useInviteCopy();
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="groups-row">
      <label className="shell-field">
        {label}
        <input ref={input} readOnly value={value} onFocus={event => event.target.select()} />
      </label>
      <button className={ghost} disabled={copy.kind === 'copying'} onClick={() => {
        input.current?.select();
        void write(value);
      }}>Copy</button>
      <span role="status">
        {copy.kind === 'copying' && 'Copying…'}
        {copy.kind === 'copied' && 'Copied'}
        {copy.kind === 'manual' && 'Clipboard blocked. Select and copy the value manually before pasting.'}
      </span>
    </div>
  );
}

// Whether the last command was refused. It decides if a form keeps its text.
const Refused = createContext(false);
// Whether the socket is free. An automatic marker never waits in line.
const Idle = createContext(false);

/** Kept sent nothing and leaves the text. Finished needs no request. Anything
 * else waits for the server's answer. */
type Submitted = 'kept' | 'finished' | void;

function Entry({ busy, label, action, onSubmit, secret = false, initial = '', children }: {
  busy: boolean; label: string; action: string; onSubmit: (value: string, data: FormData) => Submitted;
  secret?: boolean; initial?: string; children?: React.ReactNode;
}) {
  const refused = useContext(Refused);
  const [stored, dispatch] = useReducer(entryTransition, { kind: 'typing', round: 0 });
  const settle = { kind: 'settle', busy, refused } as const;
  const entry = entryTransition(stored, settle);
  // Keep the outcome before the next poll makes the socket busy again.
  if (entry !== stored) dispatch(settle);
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const input = data.get('value');
    const value = typeof input === 'string' ? input.trim() : '';
    if (!value) return;
    const outcome = onSubmit(value, data);
    if (outcome !== 'kept' && !initial) dispatch({ kind: outcome === 'finished' ? 'finish' : 'submit' });
  }
  return (
    <form key={entry.round} className="groups-row" onSubmit={submit}>
      <label className="shell-field">
        {label}
        <input key={initial} name="value" type={secret ? 'password' : 'text'} autoComplete="off" spellCheck={false} maxLength={secret ? 256 : 48} required pattern=".*\S.*" defaultValue={initial} />
      </label>
      {children}
      <button disabled={busy} className={accent}>{action}</button>
    </form>
  );
}

// Only the joined channel subscribes to media activity. Other channels
// render the consent-filtered server list, even for a shared contact.
function GroupShortcuts({ groups, media, voice, code, chat, busy, send }: {
  groups: GroupSnapshot[]; media: GroupMedia; voice: VoiceSession; code: string;
  chat: ChannelState; busy: boolean; send: Send;
}) {
  const { contacts } = useSessionState(contactsStore);
  const name = (peer: string) => peer === code ? 'You' : contacts.find(c => c.code === peer)?.name ?? peer;
  const active = activeConversation(chat);
  function jump(id: string) {
    const row = document.getElementById(id);
    row?.focus({ preventScroll: true });
    row?.scrollIntoView({ block: 'start' });
  }
  function conversation(group: GroupSnapshot, index: number, channel: GroupSnapshot['channels'][number], label: string) {
    const selected = active?.groupId === group.id && active.channelId === channel.id;
    return (
      <button key={channel.id} disabled={busy} aria-current={selected} onClick={() => {
        jump(anchor(index, group.channels.indexOf(channel)));
        if (!selected) send({ type: 'history', groupId: group.id, channelId: channel.id });
      }}>
        {label}
        {!!channel.unread && <small> · {countLabel(channel.unread, 'unread')}</small>}
        {!!channel.mentions && <small> · {countLabel(channel.mentions, 'mention')}</small>}
      </button>
    );
  }
  const directs = groups.filter(g => g.direct && !g.members.some(m => m.blocked));
  return (
    <nav className="group-shortcuts" aria-label="Group shortcuts">
      {directs.length > 0 && <div className="shell-sidebar__heading">Direct messages</div>}
      {directs.map(group => {
        const { peer, state } = group.direct!;
        const index = groups.indexOf(group);
        const channel = group.channels.find(c => c.kind === 'text');
        if (state === 'active' && channel) return conversation(group, index, channel, name(peer));
        return <button key={group.id} onClick={() => jump(channel
          ? anchor(index, group.channels.indexOf(channel)) : 'direct-' + index)}>
          {name(peer)} · {state === 'incoming' ? 'Request' : state === 'outgoing' ? 'Pending' : 'Archive'}
        </button>;
      })}
      {groups.map((group, index) => {
        if (group.direct) return null;
        const online = group.members.filter(m => m.online && !m.blocked);
        return <div key={group.id} role="group" aria-label={group.name}>
          <button className="group-shortcuts__title" onClick={() => jump('group-' + index)}>{group.name}</button>
          {group.channels.map((channel, offset) => {
            if (channel.kind === 'text') return conversation(group, index, channel, '# ' + channel.name);
            if (!group.voiceEnabled) return null;
            const joined = voice.kind === 'connected' && voice.groupId === group.id && voice.channelId === channel.id;
            return <div key={channel.id}>
              <button aria-current={joined} onClick={() => jump(anchor(index, offset))}>Voice · {channel.name}</button>
              <div className="group-shortcuts__people">
                {joined ? <JoinedRoster media={media} /> : online.filter(m => m.voiceChannelId === channel.id)
                  .map(m => <div key={m.code}>{name(m.code)}</div>)}
              </div>
            </div>;
          })}
          {online.length > 0 && <details className="group-shortcuts__people">
            <summary>Online ({online.length})</summary>
            {online.map(m => <div key={m.code}>{name(m.code)}</div>)}
          </details>}
        </div>;
      })}
    </nav>
  );
}

function JoinedRoster({ media }: { media: GroupMedia }) {
  const current = useSessionState(media);
  const { contacts } = useSessionState(contactsStore);
  if (current?.snapshot.kind !== 'connected') return null;
  const snapshot = current.snapshot;
  return snapshot.participants.map(person => {
    const screen = person.local
      ? ['live', 'paused', 'switching'].includes(snapshot.sharing.kind) && { paused: snapshot.sharing.kind === 'paused' }
      : snapshot.screens.find(item => item.identity === person.identity);
    const name = person.local ? 'You' : contacts.find(contact => contact.code === person.name)?.name ?? person.name;
    const status = person.muted ? 'Muted' : person.speaking ? 'Speaking' : 'Mic on';
    return (
      <span key={person.identity} className="groups-row">
        <strong>{name}</strong>
        <span className={status === 'Speaking' ? 'groups-online' : undefined}>{status}</span>
        {screen && <span>{screen.paused ? 'Screen paused' : 'Sharing screen'}</span>}
      </span>
    );
  });
}

function Composer({ groupId, channelId, send, busy, direct, choices, reply, cancel, input, lastSent }: {
  lastSent?: string;
  reply: ReturnType<typeof resolveReply>; cancel: () => void; input: React.RefObject<HTMLTextAreaElement | null>;
  choices: string[];
  groupId: string; channelId: string; send: Send; busy: boolean; direct: boolean;
}) {
  const { contacts } = useSessionState(contactsStore);
  const [stored, change] = useReducer(draftTransition, { kind: 'writing', body: '' });
  const settle = { kind: 'settle', lastSent, open: busy } as const;
  const draft = draftTransition(stored, settle);
  // Keep the outcome before the next poll makes the socket busy again.
  if (draft !== stored) change(settle);
  const { body } = draft;
  const setBody = (text: string) => change({ kind: 'input', body: text });
  const valid = validMessage(body) && reply.kind !== 'unavailable';
  return (
    <form onSubmit={event => {
      event.preventDefault();
      if (!valid || busy) return;
      const nonce = crypto.randomUUID();
      change({ kind: 'submit', nonce });
      // The Send button disables itself, which would drop the focus.
      input.current?.focus();
      send({ type: 'postMessage', groupId, channelId, body, nonce,
        ...(reply.kind === 'replying' && { replyTo: reply.target }) });
    }}>
      {reply.kind !== 'plain' && <div className="groups-row">
        <span role="status">{reply.kind === 'unavailable' ? 'Original message unavailable' :
          <>Replying to {reply.original.author} <bdi>{Array.from(reply.original.body).slice(0, 120).join('')}</bdi></>}</span>
        <button type="button" className={ghost} disabled={busy} onClick={cancel}>Cancel reply</button>
      </div>}
      <label className="shell-field">Message
        <textarea ref={input} rows={3} value={body} onChange={event => setBody(event.target.value)} />
      </label>
      <div className="groups-row">
        {choices.length > 0 && (
          <label className="shell-field">Mention
            <select value="" aria-label="Mention" onChange={event => {
              const code = event.target.value;
              const field = input.current;
              if (!field || !choices.includes(code)) return;
              const { selectionStart, selectionEnd } = field;
              const token = mentionToken(body, selectionStart, selectionEnd, code);
              if (messageTooLong(body.slice(0, selectionStart) + token + body.slice(selectionEnd))) {
                field.focus();
                window.alert('Shorten your message to add this mention.');
                return;
              }
              field.setRangeText(token, selectionStart, selectionEnd, 'end');
              setBody(field.value);
              field.focus();
            }}>
              <option value="">Choose a person</option>
              {choices.map(code => {
                const name = contacts.find(contact => contact.code === code)?.name;
                return <option key={code} value={code}>{name ? name + ' · ' : ''}{code}</option>;
              })}
            </select>
          </label>
        )}
        {messageTooLong(body) && <span role="status">Message too long. Shorten it before sending.</span>}
        <button type="submit" className={accent} disabled={busy || !valid}>Send</button>
      </div>
      <p className="shell-panel__note">{direct
        ? 'Stored on this server. Both participants and the server operator can read retained messages.'
        : 'Stored on this server. The operator and current and future group members can read retained messages.'}</p>
    </form>
  );
}

function ReadBoundary({ command, send }: { command: Extract<GroupCommand, { type: 'markRead' }>; send: Send }) {
  const end = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const node = end.current;
    const list = node?.closest('ol');
    if (!node || !list) return;
    const viewport = window.visualViewport;
    const cancel = new AbortController();
    const check = () => {
      if (cancel.signal.aborted || document.visibilityState !== 'visible' || !document.hasFocus() ||
          list.scrollHeight - list.scrollTop - list.clientHeight > 1) return;
      const point = readPoint(node.getBoundingClientRect(), viewport ?? {
        offsetLeft: 0, offsetTop: 0, width: window.innerWidth, height: window.innerHeight,
      });
      // Hit testing also excludes clipping by scrolling ancestors and overlays.
      if (point && document.elementFromPoint(point.x, point.y) === node) send(command);
    };
    const options = { signal: cancel.signal, capture: true };
    window.addEventListener('focus', check, options);
    window.addEventListener('scroll', check, options);
    window.addEventListener('resize', check, options);
    viewport?.addEventListener('resize', check, options);
    viewport?.addEventListener('scroll', check, options);
    document.addEventListener('visibilitychange', check, options);
    const observer = typeof IntersectionObserver === 'undefined' ? undefined : new IntersectionObserver(check);
    observer?.observe(node);
    const frame = requestAnimationFrame(check);
    return () => {
      cancel.abort();
      observer?.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [command, send]);
  return <span className="groups-read-boundary" ref={end} aria-hidden="true" />;
}

function OwnMessage({ groupId, channelId, messageId, revision, body, send, busy, page, state, dispatch }: {
  groupId: string; channelId: string; messageId: string; revision: number;
  body: string; send: Send; busy: boolean;
  page: ChannelMessage[]; state: Editor; dispatch: (event: EditorEvent) => void;
}) {
  const target = { groupId, channelId, messageId, revision };
  if ((state.kind !== 'editing' && state.kind !== 'saving') || state.target.id !== messageId) return (
    <>
      <p dir="auto">{body}</p>
      <div className="groups-row">
        <button type="button" className={ghost} disabled={busy || state.kind !== 'reading'}
          onClick={() => dispatch({ kind: 'edit', target: { id: messageId, revision }, body })}>Edit message</button>
        <button type="button" className={danger} disabled={busy} onClick={() => {
          if (window.confirm('Delete this message for everyone in the channel?')) {
            send({ type: 'deleteMessage', ...target });
          }
        }}>Delete message</button>
      </div>
    </>
  );
  const valid = state.body !== body && validMessage(state.body);
  return (
    <form onSubmit={event => {
      event.preventDefault();
      if (busy || !valid) return;
      dispatch({ kind: 'submit', page });
      send({ type: 'editMessage', ...target, body: state.body });
    }}>
      <label className="shell-field">Edit message
        <textarea rows={3} value={state.body} readOnly={state.kind === 'saving'}
          onChange={event => dispatch({ kind: 'input', body: event.target.value })} />
      </label>
      <div className="groups-row">
        {messageTooLong(state.body) && <span role="status">Message too long. Shorten it before saving.</span>}
        <button type="submit" className={accent} disabled={busy || !valid}>Save changes</button>
        <button type="button" className={ghost} disabled={busy}
          onClick={() => dispatch({ kind: 'cancel' })}>Cancel edit</button>
      </div>
    </form>
  );
}

function NotificationControls({ groupId, channel, send, busy }: {
  groupId: string; channel: GroupSnapshot['channels'][number]; send: Send; busy: boolean;
}) {
  return <>
    {!!channel.unread && <span className="groups-unread">{countLabel(channel.unread, 'unread')}</span>}
    {!!channel.mentions && <span className="groups-unread">{countLabel(channel.mentions, 'mention')}</span>}
    {channel.notificationMode && (
      <label className="shell-field">Notifications
        <select aria-label="Notifications" disabled={busy} value={channel.notificationMode} onChange={event => {
          const mode = event.target.value;
          if (mode === 'all' || mode === 'mentions' || mode === 'muted') {
            send({ type: 'setNotifications', groupId, channelId: channel.id, mode });
          }
        }}>
          <option value="all">All messages</option>
          <option value="mentions">Mentions only</option>
          <option value="muted">Muted</option>
        </select>
      </label>
    )}
  </>;
}

function TextChannel({ group, channel, code, chat, send, closeChat, busy }: {
  busy: boolean;
  group: GroupSnapshot; channel: GroupSnapshot['channels'][number]; code: string;
  chat: ChannelState; send: Send; closeChat: () => void;
}) {
  const groupId = group.id;
  const peer = group.direct?.peer;
  const archived = group.direct?.state === 'archived';
  const channelId = channel.id;
  const latest = () => send({ type: 'history', groupId, channelId });
  const active = activeConversation(chat);
  // Explicit navigation replaces the query even on the same page.
  // Background refreshes reuse it so they never move the reader.
  const query = chat.kind === 'page' ? chat.query : undefined;
  const position = useCallback((list: HTMLOListElement | null) => {
    if (list) list.scrollTop = query?.before ? 0 : list.scrollHeight;
  }, [query]);
  if (chat.kind === 'closed' || chat.kind === 'retired' || (archived && chat.kind === 'retry') ||
      active?.channelId !== channelId || active.groupId !== groupId) {
    const label = archived ? 'Open archive' : peer ? 'Open DM' : 'Open chat';
    return <button disabled={busy} className={ghost} onClick={latest}
      aria-label={peer ? label : 'Open ' + channel.name}>{label}</button>;
  }
  const read = !archived && chat.kind === 'page' ? chat.read : { kind: 'none' as const };
  return (
    <section className="groups-chat" aria-label={archived ? 'Archived messages with ' + peer :
      peer ? 'Messages with ' + peer : 'Messages in ' + channel.name}>
      <div className="groups-row">
        {chat.kind === 'page' && <>
          {chat.page.hasOlder && chat.page.messages.length > 0 &&
            <button disabled={busy} className={ghost} onClick={() => send({
              ...chat.query, before: chat.page.messages[0]!.id,
            })}>Older messages</button>}
          <button disabled={busy} className={ghost} onClick={latest}>Latest messages</button>
          {read.kind !== 'none' &&
            <button disabled={busy} className={ghost} onClick={() => send(read.command)}>Mark read</button>}
        </>}
        <button disabled={busy} className={ghost} onClick={closeChat}>Close chat</button>
      </div>
      {chat.kind === 'retry' ? <>
        <p role="alert">Delivery unconfirmed. Retry reuses the send ID. If the send ID has expired, retry may post a new message.</p>
        <p dir="auto">{chat.post.body}</p>
        <button disabled={busy} className={accent} onClick={() => send(chat.post)}>Retry send</button>
      </> : <>
        {chat.kind === 'interrupted' ? <div className="groups-row">
          <p role="status">History could not refresh.{!archived && ' You can keep typing. Retry history to enable Send.'}</p>
          <button disabled={busy} className={ghost} onClick={() => send(chat.query)}>Retry history</button>
        </div> : <form className="groups-row" role="search" autoComplete="off" key={channelId} onSubmit={event => {
          event.preventDefault();
          const value = new FormData(event.currentTarget).get('term');
          const query = typeof value === 'string' ? searchTerm(value) : '';
          if (!busy && query) send({ type: 'searchMessages', groupId, channelId, query });
        }}>
          <label className="shell-field">Search messages
            <input type="search" name="term" required maxLength={128} placeholder="Words or phrase" />
          </label>
          <button className={ghost} disabled={busy}>Search</button>
        </form>}
        {chat.query.type === 'searchMessages' && <p role="status">Results for <bdi>{chat.query.query}</bdi></p>}
        {chat.kind === 'page' && chat.page.messages.length === 0 && <p>No messages on this page.</p>}
      </>}
      {/* Mounted in every state, so text typed during a send outlives its failure. */}
      <ChannelPosts key={channelId} chat={chat} group={group} channel={channel}
        code={code} send={send} busy={busy || chat.kind !== 'page'} position={position} />
      {/* Uploads use their own socket, so they outlive a failed refresh or post. */}
      {!archived && <ShareFile key={'file-' + channelId} target={{ groupId, channelId }} />}
    </section>
  );
}

const reactions: Record<Reaction, string> = {
  like: '\u{1f44d}', love: '\u2764\ufe0f', laugh: '\u{1f602}', celebrate: '\u{1f389}', surprised: '\u{1f62e}',
};

function MessageReactions({ message, query, send, busy }: {
  message: ChannelMessage; query: Extract<ChannelState, { kind: 'page' }>['query']; send: Send; busy: boolean;
}) {
  const counts = message.reactions;
  if (!counts) return null;
  const totals = counts.map(({ reaction, count, mine }) =>
    <span key={reaction} title={reaction}>{reactions[reaction]} {count}{mine && ' (you)'}</span>);
  if (message.revision === undefined) return <div className="groups-row">{totals}</div>;
  return <details className="groups-reactions">
    <summary>React {totals}</summary>
    <div className="groups-row">
      {(Object.keys(reactions) as Reaction[]).map(reaction => {
        const command = reactionCommand(query, message, reaction);
        return command && <button className={ghost} type="button" key={reaction} disabled={busy}
          aria-pressed={!command.active} onClick={() => send(command)}>
          <span aria-hidden="true">{reactions[reaction]}</span> {reaction}
        </button>;
      })}
    </div>
  </details>;
}

function ChannelPosts({ chat, group, channel, code, send, busy, position }: {
  chat: Extract<ChannelState, { kind: 'page' | 'interrupted' | 'retry' }>; group: GroupSnapshot; channel: GroupSnapshot['channels'][number];
  code: string; send: Send; busy: boolean; position: (node: HTMLOListElement | null) => void;
}) {
  const { contacts } = useSessionState(contactsStore);
  const [choice, dispatch] = useReducer(chooseReply, { kind: 'plain' });
  const [storedEditor, edit] = useReducer(editTransition, { kind: 'reading' });
  const input = useRef<HTMLTextAreaElement>(null);
  const idle = useContext(Idle);
  const groupId = group.id;
  const channelId = channel.id;
  const peer = group.direct?.peer;
  const archived = group.direct?.state === 'archived';
  const read = archived || chat.kind !== 'page' ? { kind: 'none' as const } : chat.read;
  const messages = chat.kind === 'page' ? chat.page.messages : [];
  const settle = { kind: 'settle', page: chat.kind === 'page' ? chat.page.messages : undefined, busy } as const;
  const editor = editTransition(storedEditor, settle);
  if (editor !== storedEditor) edit(settle);
  const lastSent = chat.kind === 'retry' ? undefined : chat.lastSent;
  // An unconfirmed post carries its own reply target.
  const reply = chat.kind === 'retry' ? { kind: 'plain' as const } : resolveReply(choice, messages, lastSent);
  const firstUnread = !archived ? messages.findIndex(message => message.unread) : -1;
  return <>
    {chat.kind === 'page' && <ol ref={position} aria-label="Channel history">
      {messages.map((message, index) => (
        <li key={message.id} className={message.mentioned ? 'groups-mentioned' : undefined}>
          {index === firstUnread && <div className="groups-divider" role="separator" aria-label="New messages">New messages</div>}
          <strong>{message.author === code ? 'You' : contacts.find(person => person.code === message.author)?.name ?? message.author}</strong>
          {' '}<time>{new Date(message.sentAt * 1000).toLocaleString()}</time>
          {!!message.revision && <small> Edited</small>}
          {message.mentioned && <small className="groups-mention-label">Mentioned you</small>}
          {message.reply && <blockquote dir="auto">{message.reply.kind === 'visible'
            ? <><strong>{message.reply.author}</strong> <bdi>{message.reply.excerpt}</bdi></>
            : 'Original message unavailable'}</blockquote>}
          {!archived && message.revision !== undefined &&
            <button type="button" className={ghost} disabled={busy} onClick={() => {
              dispatch({ kind: 'select', target: { id: message.id, revision: message.revision! }, after: chat.lastSent });
              input.current?.focus();
            }}>Reply</button>}
          {!archived && message.author === code && message.revision !== undefined
            ? <OwnMessage key={message.revision} groupId={groupId} channelId={channelId} messageId={message.id}
                revision={message.revision} body={message.body} send={send} busy={busy}
                page={messages} state={editor} dispatch={edit} />
            : <p dir="auto">{message.body}</p>}
          {message.attachment?.type === 'expired' && <small>Attachment expired</small>}
          {message.attachment?.type === 'available' && <MessageFile target={{ groupId, channelId }}
            messageId={message.id} file={message.attachment} />}
          <MessageReactions key={'reactions-' + (message.revision ?? 'archive')} message={message} query={chat.query} send={send} busy={busy} />
          {read.kind === 'available' && idle && message.id === read.command.through &&
            <ReadBoundary command={read.command} send={send} />}
        </li>
      ))}
    </ol>}
    {editor.kind === 'retired' && <div className="groups-row">
      <p role="status">The message you were editing changed or left this page. Your edit was not saved.</p>
      <label className="shell-field">Unsaved edit
        <textarea rows={3} readOnly value={editor.body} />
      </label>
      <button type="button" className={ghost} onClick={() => edit({ kind: 'cancel' })}>Discard edit</button>
    </div>}
    {!archived && <Composer direct={!!peer} choices={recipients(group, channel, code)} busy={busy}
      lastSent={lastSent} input={input} reply={reply} cancel={() => dispatch({ kind: 'cancel' })} groupId={groupId} channelId={channelId} send={send} />}
  </>;
}

function Direct({ group, send, code, busy, chat, closeChat, index }: {
  index: number;
  group: GroupSnapshot; send: Send; code: string; busy: boolean; chat: ChannelState; closeChat: () => void;
}) {
  const { contacts } = useSessionState(contactsStore);
  if (!group.direct) return null;
  const { peer, state, endedAt } = group.direct;
  const ended = endedAt === undefined ? '' : new Date(endedAt * 1000).toLocaleString();
  const channel = group.channels.find(item => item.kind === 'text');
  const name = contacts.find(contact => contact.code === peer)?.name;
  return (
    <section aria-label={(state === 'archived' ? 'Archive with ' : 'DM with ') + peer}
      className="groups-row" tabIndex={-1} id={channel ? anchor(index, group.channels.indexOf(channel)) : 'direct-' + index}>
      <strong>{name} {peer}</strong>
      {state === 'archived' ? <>
        <span>Read-only archive</span>
        {ended && <time>Ended {ended}</time>}
        <button className={danger} disabled={busy} onClick={() => {
          if (window.confirm('Erase the archive with ' + peer + (ended ? ' from ' + ended : '') +
              '? This permanently removes its remaining history from the live server.')) {
            send({ type: 'eraseArchive', id: group.id });
          }
        }}>Erase archive</button>
        {channel && <TextChannel group={group} channel={channel} code={code} chat={chat}
          busy={busy} send={send} closeChat={closeChat} />}
      </> : state === 'active' ? <>
        {channel && <NotificationControls groupId={group.id} channel={channel} send={send} busy={busy} />}
        <button className={danger} disabled={busy} onClick={() => {
          if (window.confirm('Block ' + peer + '? This hides the conversation for both people and disconnects shared voice.')) {
            send({ type: 'block', code: peer });
          }
        }}>Block</button>
        <button className={danger} disabled={busy} onClick={() => {
          if (window.confirm('End this DM with ' + peer + '? You immediately lose access. They keep a read-only archive. A new conversation requires a fresh request and acceptance.')) {
            send({ type: 'endDirect', id: group.id });
          }
        }}>End DM</button>
        {channel && <TextChannel group={group} channel={channel} code={code} chat={chat}
          busy={busy} send={send} closeChat={closeChat} />}
      </> : <>
        {state === 'incoming'
          ? <button className={accent} disabled={busy} onClick={() => send({ type: 'acceptDirect', id: group.id })}>Accept DM</button>
          : <span>Request sent</span>}
        <button className={ghost} disabled={busy} onClick={() => send({ type: 'dismissDirect', id: group.id })}>
          {state === 'incoming' ? 'Decline DM' : 'Cancel request'}
        </button>
      </>}
    </section>
  );
}

function Group({ group, send, code, busy, children, voice, recovering, media, chat, closeChat, peers, index }: {
  index: number;
  peers: ReadonlySet<string>;
  chat: ChannelState; closeChat: () => void;
  media: GroupMedia;
  group: GroupSnapshot; send: Send; code: string; busy: boolean; children: React.ReactNode; voice: VoiceSession; recovering: boolean;
}) {
  const { contacts } = useSessionState(contactsStore);
  const groupId = group.id;
  const role = group.members.find(member => member.code === code)?.role;
  const owner = role === 'owner';
  const manage = owner || role === 'moderator';
  const online = group.members.filter(member => member.online && !member.blocked);
  const remaining = group.members.filter(member => !member.online || member.blocked);
  function confirm(message: string, command: GroupCommand) {
    if (window.confirm(message)) send(command);
  }
  return (
    <section className="shell-panel" aria-label={group.name} tabIndex={-1} id={'group-' + index}>
      <div className="groups-row">
        <h2>{group.name}</h2>
        <span className={online.length ? 'groups-online' : undefined}>{online.length} online</span>
        <span>{role}</span>
      </div>
      <label className="groups-visibility">
        <input
          type="checkbox"
          checked={group.showPresence}
            disabled={busy}
          aria-describedby={'visibility-' + groupId}
          onChange={event => send({ type: 'setPresence', groupId, visible: event.target.checked })}
        />
        Show me online from this device
      </label>
      {group.showPresence && group.showVoice !== undefined && (group.voiceEnabled || group.showVoice) && (
        <label className="groups-visibility">
          <input
            type="checkbox"
            checked={group.showVoice}
            disabled={busy}
            onChange={event => send({ type: 'setPresence', groupId, visible: true, includeVoice: event.target.checked })}
          />
          Also show my voice channel to group members
        </label>
      )}
      <p id={'visibility-' + groupId} className="shell-panel__note">
        Members can see when this account is connected to Clarity, even outside Groups.
        Other devices have their own setting. Blocks hide status both ways.
      </p>
      {owner && (
        <details>
          <summary>Group settings</summary>
          <Entry busy={busy} label="Group name" initial={group.name} action="Rename group" onSubmit={name => send({ type: 'rename', groupId, name })} />
          <button disabled={busy} className={danger} onClick={() => confirm('Permanently delete ' + group.name + ' and all its channels for everyone?', { type: 'delete', groupId })}>Delete group</button>
        </details>
      )}
      <h3>Channels</h3>
      {group.channels.some(channel => channel.kind === 'voice') && (group.voiceEnabled ?
        <p className="shell-panel__note">Join muted. People in the channel see you even with presence hidden. Blocks prevent joining the same channel. Leaving Groups closes voice.</p>
        : <p className="shell-panel__note">Voice calling is disabled on this server.</p>
      )}
      {group.channels.length === 0 && <p>No channels yet.</p>}
      {group.channels.map((channel, offset) => (
        <div key={channel.id} className="groups-row" tabIndex={-1} id={anchor(index, offset)}>
          <strong>{channel.name}</strong> {channel.kind}
          {channel.kind === 'text' && <NotificationControls groupId={groupId} channel={channel} send={send} busy={busy} />}
          {channel.kind === 'text' && <TextChannel busy={busy} group={group} channel={channel} code={code}
            chat={chat} send={send} closeChat={closeChat} />}
          {group.voiceEnabled && channel.kind === 'voice' && !recovering && (
            'channelId' in voice && voice.channelId === channel.id && voice.groupId === groupId
              ? <span className="groups-online">{voice.kind === 'connected' ? 'Connected' : 'Joining…'}</span>
              : <button className={ghost} disabled={busy} onClick={() => send({ type: 'joinVoice', groupId, channelId: channel.id })}>
                  {'channelId' in voice ? 'Switch voice' : 'Join voice'} · {channel.name}
                </button>
          )}
          {group.voiceEnabled && channel.kind === 'voice' && (
            voice.kind === 'connected' && voice.groupId === groupId && voice.channelId === channel.id
              ? <JoinedRoster media={media} />
              : online.filter(member => member.voiceChannelId === channel.id)
                .map(member => (
                  <span className="groups-online" key={member.code}>
                    In voice: {member.code === code ? 'You' : contacts.find(contact => contact.code === member.code)?.name ?? member.code}
                  </span>
                ))
          )}
          {manage && (
            <details>
              <summary>Manage {channel.name}</summary>
              <Entry busy={busy} label="Channel name" initial={channel.name} action="Rename" onSubmit={name => send({ type: 'renameChannel', groupId, channelId: channel.id, name })} />
              <button disabled={busy} className={danger} onClick={() => confirm('Delete channel ' + channel.name + '?', { type: 'deleteChannel', groupId, channelId: channel.id })}>Delete channel</button>
            </details>
          )}
        </div>
      ))}
      {manage && (
        <Entry busy={busy} label="New channel" action="Add channel" onSubmit={(name, data) => send({
          type: 'createChannel', groupId, name, kind: data.get('kind') === 'voice' ? 'voice' : 'text',
        })}>
          <label className="shell-field">Type<select name="kind"><option value="text">Text</option><option value="voice">Voice</option></select></label>
        </Entry>
      )}
      {manage && (
        <>
          <h3>Invitations</h3>
          <p>Each code works once. Copy it before making another change.</p>
          <form className="groups-row" onSubmit={event => {
            event.preventDefault();
            send({ type: 'createInvite', groupId, ttlSeconds: Number(new FormData(event.currentTarget).get('ttl')) });
          }}>
            <label className="shell-field">Expires after
              <select name="ttl" defaultValue="86400">
                <option value="3600">1 hour</option>
                <option value="86400">1 day</option>
                <option value="604800">7 days</option>
              </select>
            </label>
            <button disabled={busy} className={accent}>Create invitation</button>
          </form>
          {children}
          {group.invites.map(invite => (
            <div className="groups-row" key={invite.id}>
              <span>{invite.id.slice(0, 8)} · Expires {new Date(invite.expiresAt * 1000).toLocaleString()}</span>
              <button disabled={busy} className={danger} onClick={() => send({ type: 'revokeInvite', groupId, inviteId: invite.id })}>Revoke</button>
            </div>
          ))}
        </>
      )}
      <h3>Members ({group.members.length})</h3>
      {[...online, ...remaining].map(member => {
        const self = code === member.code;
        const target = { groupId, code: member.code };
        const name = self ? 'You' : contacts.find(contact => contact.code === member.code)?.name;
        return (
          <div className="groups-row" key={member.code}>
            <strong>{name} {member.code}</strong>
            {member.online && !member.blocked && <span className="groups-online">Online</span>}
            <span>{member.role}</span>
            {!self && !member.blocked && !peers.has(member.code) &&
              <button className={ghost} disabled={busy} onClick={() => send({ type: 'requestDirect', ...target })}>Request DM</button>}
            {!self && (member.blocked ? <span>Blocked</span> : (
              <button disabled={busy} className={ghost} onClick={() => confirm(
                'Block DMs, presence and friend requests with ' + member.code + '? This disconnects both of you from voice. Shared groups stay visible.',
                { type: 'block', code: member.code },
              )}>Block</button>
            ))}
            {!self && owner && (
              <>
                <button disabled={busy} className={ghost} onClick={() => send({ type: 'setRole', ...target, role: member.role === 'moderator' ? 'member' : 'moderator' })}>
                  {member.role === 'moderator' ? 'Remove moderator' : 'Make moderator'}
                </button>
                <button disabled={busy} className={ghost} onClick={() => confirm('Give ownership of ' + group.name + ' to ' + member.code + '? You will lose owner controls.', { type: 'transfer', ...target })}>Transfer ownership</button>
              </>
            )}
            {!self && (owner || (manage && member.role === 'member')) && (
              <>
                <button disabled={busy} className={danger} onClick={() => confirm('Remove ' + member.code + ' from this group?', { type: 'kick', ...target })}>Kick</button>
                <button disabled={busy} className={danger} onClick={() => confirm('Remove ' + member.code + ' and prevent rejoining?', { type: 'ban', ...target })}>Ban</button>
              </>
            )}
          </div>
        );
      })}
      {manage && group.bans.map(banned => (
        <div className="groups-row" key={banned}>
          Banned · {banned}
          <button disabled={busy} className={ghost} onClick={() => send({ type: 'unban', groupId, code: banned })}>Unban</button>
        </div>
      ))}
      {!owner && <button disabled={busy} className={danger} onClick={() => confirm('Leave ' + group.name + '? You will need a new invitation to return.', { type: 'leave', groupId })}>Leave group</button>}
    </section>
  );
}

/** A fresh engine for each grant. Dispose before starting the next one. */
class GroupMedia {
  #state: MediaState<VoiceEngine, VoiceSnapshot> = { kind: 'idle' };
  #preferences?: VoicePreferences;
  readonly #listeners = new Set<() => void>();

  #apply(event: Parameters<typeof mediaTransition<VoiceEngine, VoiceSnapshot>>[1]) {
    const next = mediaTransition(this.#state, event);
    if (next === this.#state) return false;
    this.#state = next;
    return true;
  }

  #notify() { this.#listeners.forEach(listener => listener()); }

  getSnapshot() { return this.#state.kind === 'active' ? this.#state.current : null; }
  subscribe(listener: () => void) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  start(url: string, token: string, update: (kind: 'connected' | 'failure') => void, ice?: IceConfiguration) {
    const ticket = Symbol();
    this.#apply({ kind: 'start', ticket });
    void this.#load(ticket, url, token, update, ice).catch(() => {
      if (this.#state.kind !== 'idle' && this.#state.ticket === ticket) update('failure');
    });
  }

  async #load(ticket: symbol, url: string, token: string, update: (kind: 'connected' | 'failure') => void, ice?: IceConfiguration) {
    // Keep the voice SDK out of the guest and screen-sharing startup paths.
    const { VoiceEngine, VoicePreferences } = await import('@/features/voice/voice-engine');
    if (this.#state.kind !== 'loading' || this.#state.ticket !== ticket) return;
    const engine = new VoiceEngine(snapshot => {
      if (!this.#apply({ kind: 'update', engine, snapshot })) return;
      if (snapshot.kind === 'failed' || snapshot.kind === 'idle') update('failure');
      else if (snapshot.kind === 'connected') update('connected');
      this.#notify();
    }, this.#preferences ??= new VoicePreferences());
    this.#apply({ kind: 'mount', ticket, engine, snapshot: engine.snapshot });
    this.#notify();
    await engine.join(url, token, ice);
  }

  refreshIce(ice: IceConfiguration) {
    return this.getSnapshot()?.engine.refreshIce(ice) ?? false;
  }

  stop() {
    const previous = this.getSnapshot();
    this.#apply({ kind: 'stop' });
    if (previous) void previous.engine.leave().catch(() => undefined);
    this.#notify();
  }
}

function VoicePanel({ media, voice, groups, leave }: {
  media: GroupMedia; voice: VoiceSession; groups: GroupSnapshot[]; leave: () => void;
}) {
  const current = useSessionState(media);
  if (voice.kind === 'idle') return null;
  if (voice.kind === 'failed') return (
    <div className="shell-panel groups-row groups-notice" role="alert">
      {voice.message}
      <button className={ghost} onClick={leave}>Dismiss</button>
    </div>
  );
  if (voice.kind === 'releasing') return <p role="status">Leaving voice…</p>;
  const group = groups.find(entry => entry.id === voice.groupId);
  const channel = group?.channels.find(entry => entry.id === voice.channelId);
  const interrupted = current?.snapshot.path === 'interrupted';
  return (
    <section className="shell-panel groups-voice" aria-label="Voice session">
      <div className="groups-row">
        <h2>{group?.name} · {channel?.name}</h2>
        <span role="status" className={voice.kind === 'connected' && !interrupted ? 'groups-online' : undefined}>
          {voice.kind !== 'connected' ? 'Joining voice…' : interrupted ? 'Voice interrupted' : 'Voice connected'}
        </span>
        <button className={danger} onClick={leave}>Leave voice</button>
      </div>
      {current && voice.kind === 'connected' && <>
        <p className="shell-panel__note">
          {interrupted ? 'Audio and video may resume automatically. Leave voice to stop all capture.'
            : current.snapshot.path === 'relay' ? 'Voice server via TURN'
            : current.snapshot.path === 'direct' ? 'Direct to voice server'
              : current.snapshot.path === 'mixed' ? 'Voice server via direct and TURN connections'
                : 'Voice network path unavailable'}
        </p>
        <VoiceControls key={voice.id} {...current} />
      </>}
    </section>
  );
}

const processingLabels = {
  echoCancellation: 'Echo cancellation',
  noiseSuppression: 'Noise suppression',
  autoGainControl: 'Automatic gain control',
} as const;

function editingTarget(target: EventTarget | null) {
  return target instanceof Element &&
    target.closest('input:not([type="checkbox"]), select, textarea, [contenteditable], [role="textbox"]');
}

function talkPress(event: KeyboardEvent) {
  return !event.defaultPrevented && !event.repeat && !event.isComposing &&
    !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && !document.hidden;
}

function VoiceControls({ engine, snapshot }: { engine: VoiceEngine; snapshot: VoiceSnapshot }) {
  const { contacts } = useSessionState(contactsStore);
  const hold = useRef<HTMLButtonElement>(null);
  const { muted, deafened, pushToTalk, requesting } = snapshot;
  const supported = navigator.mediaDevices?.getSupportedConstraints?.();
  const [test, dispatch] = useReducer(micTestTransition, { kind: 'idle' });
  const testing = 'ticket' in test;
  const missingOutput = snapshot.supportsOutput && snapshot.output &&
    !snapshot.outputs.some(device => device.id === snapshot.output);
  const ticket = testing ? test.ticket : undefined;
  const constraints = testing ? test.constraints : undefined;
  useEffect(() => {
    if (ticket && constraints) return measureMicrophone(ticket, constraints, dispatch);
  }, [ticket, constraints]);
  useEffect(() => {
    if (!pushToTalk || deafened) return;
    function down(event: KeyboardEvent) {
      if (!talkPress(event) || editingTarget(event.target)) return;
      if (event.code === 'KeyV' || buttonKey(event)) engine.keyDown();
    }
    function buttonKey(event: KeyboardEvent) {
      return event.target === hold.current && (event.key === ' ' || event.key === 'Enter');
    }
    function up(event: KeyboardEvent) {
      if (event.code === 'KeyV' || buttonKey(event)) engine.keyUp();
    }
    function focus(event: FocusEvent) {
      if (editingTarget(event.target)) engine.keyUp();
    }
    window.addEventListener('keydown', down);
    // A control may consume the release before it bubbles back to the window.
    window.addEventListener('keyup', up, true);
    window.addEventListener('focusin', focus, true);
    return () => {
      window.removeEventListener('keydown', down);
      window.removeEventListener('keyup', up, true);
      window.removeEventListener('focusin', focus, true);
      engine.keyUp();
    };
  }, [engine, pushToTalk, deafened]);

  return (
    <>
      <div className="groups-row">
        <strong>{testing ? 'Local microphone test' : deafened ? 'Deafened' : requesting ? 'Opening microphone…' : muted ? 'Microphone off' : 'Microphone on'}</strong>
        {!pushToTalk && <button disabled={deafened || testing} className={muted && !requesting ? accent : danger}
          onClick={() => engine.mute(requesting || !muted)}>
          {requesting ? 'Cancel microphone' : muted ? 'Unmute microphone' : 'Mute microphone'}
        </button>}
        <button disabled={testing} className={ghost} onClick={() => engine.deafen(!deafened)}>{deafened ? 'Undeafen' : 'Deafen'}</button>
        <label className="groups-visibility">
          <input type="checkbox" checked={pushToTalk} disabled={deafened || testing} onChange={event => engine.pushToTalk(event.target.checked)} />
          Push to talk
        </label>
        {pushToTalk && <button ref={hold} className={accent + ' groups-hold'} disabled={deafened}
          onPointerDown={event => {
            if (!event.isPrimary || event.button !== 0) return;
            event.currentTarget.setPointerCapture(event.pointerId);
            engine.keyDown();
          }}
          onPointerUp={() => engine.keyUp()} onPointerCancel={() => engine.keyUp()}
          onLostPointerCapture={() => engine.keyUp()} onBlur={() => engine.keyUp()}
        >Hold to talk</button>}
      </div>
      {pushToTalk && <p className="shell-panel__note">Hold V or the talk button. Moving into a text field or switching tabs releases the microphone.</p>}
      {snapshot.error && <p role="alert">{snapshot.error}</p>}
      {missingOutput && <p role="status">Reconnect your speakers or choose another output under Audio devices.
        {!snapshot.muted && ' Your microphone is still on.'}</p>}
      {snapshot.playbackBlocked && <button className={ghost} onClick={() => engine.resumeAudio()}>Enable voice playback</button>}
      {testing && <div className="groups-row">
        {test.kind === 'measuring'
          ? <meter aria-label="Microphone level" min={0} max={100} value={test.level}>{test.level}%</meter>
          : <span role="status">Waiting for microphone permission…</span>}
        <span>Only you can see this level. No audio is sent.</span>
        <button className={danger} onClick={() => dispatch({ kind: 'stop', ticket: test.ticket })}>Stop test</button>
      </div>}
      {test.kind === 'failed' && <p role="alert">Microphone test failed. Check your input and browser permissions. You can still listen.</p>}
      <details>
        <summary>Audio devices</summary>
        <div className="groups-row">
          <label className="shell-field">Microphone
            <select disabled={testing} value={snapshot.input} onChange={event => engine.selectInput(event.target.value)}>
              <option value="">System default</option>
              {snapshot.input && !snapshot.inputs.some(device => device.id === snapshot.input) &&
                <option disabled value={snapshot.input}>Selected microphone unavailable</option>}
              {snapshot.inputs.map((device, index) => <option key={device.id} value={device.id}>{device.label || 'Microphone ' + (index + 1)}</option>)}
            </select>
          </label>
          {snapshot.supportsOutput ? <label className="shell-field">Speakers
            <select value={snapshot.output} onChange={event => engine.selectOutput(event.target.value)}>
              <option value="">System default</option>
              {missingOutput &&
                <option disabled value={snapshot.output}>Selected speakers unavailable</option>}
              {snapshot.outputs.map((device, index) => <option key={device.id} value={device.id}>{device.label || 'Speakers ' + (index + 1)}</option>)}
            </select>
          </label> : <p>This browser uses the system audio output.</p>}
        </div>
        <div className="groups-row">
          {(Object.keys(processingLabels) as (keyof typeof processingLabels)[]).map(key => supported?.[key] && (
            <label className="groups-visibility" key={key}>
              <input type="checkbox" checked={snapshot.processing[key]} disabled={testing}
                onChange={event => engine.setProcessing({ ...snapshot.processing, [key]: event.target.checked })} />
              {processingLabels[key]}
            </label>
          ))}
        </div>
        <p className="shell-panel__note">Some devices appear only after microphone permission. Changing input or processing mutes you. Processing options depend on browser and device support.</p>
        {!testing && <div className="groups-row">
          <button className={ghost} disabled={deafened || pushToTalk || requesting || !muted}
            onClick={() => dispatch({ kind: 'start', ticket: Symbol(), constraints: {
              deviceId: snapshot.input ? { exact: snapshot.input } : undefined, channelCount: 1, ...snapshot.processing,
            } })}>Test microphone</button>
          <span>{deafened || pushToTalk || requesting || !muted
            ? 'To test, mute your microphone and turn off deafen and push to talk.'
            : 'Check your level locally for 10 seconds without sending audio.'}</span>
        </div>}
      </details>
      <ShareControls engine={engine} snapshot={snapshot} />
      {snapshot.participants.map(person => {
        const screen = snapshot.screens.find(item => item.identity === person.identity);
        const name = person.local ? 'You'
          : contacts.find(contact => contact.code === person.name)?.name ?? (person.name || person.identity);
        return (
          <div className="groups-row" key={person.identity}>
            <strong>{name}</strong>
            {person.muted ? <span>Muted</span> : person.speaking && <span className="groups-online">Speaking</span>}
            {person.local && ['live','paused','switching'].includes(snapshot.sharing.kind) &&
              <span>{snapshot.sharing.kind === 'paused' ? 'Screen paused' : 'Sharing screen'}</span>}
            {screen && <>
              <span>{screen.paused ? 'Screen paused' : 'Sharing screen'}</span>
              <button className={ghost} disabled={!screen.watching && snapshot.screens.filter(item => item.watching).length >= WATCH_LIMIT}
                onClick={() => engine.watch(screen.id, !screen.watching)}>
                {screen.watching ? 'Stop watching ' : 'Watch '}{name}
              </button>
            </>}
            {!person.local && <>
              <button className={ghost} aria-label={(person.locallyMuted ? 'Unmute ' : 'Mute ') + name + ' for me'}
                onClick={() => engine.localMute(person.identity, !person.locallyMuted)}>
                {person.locallyMuted ? 'Unmute for me' : 'Mute for me'}
              </button>
              <label className="groups-volume">
                <input type="range" aria-label={'Volume for ' + name} min="0" max="100" value={person.volume}
                  onChange={event => engine.volume(person.identity, event.target.valueAsNumber)} />
                {person.volume}%
              </label>
            </>}
          </div>
        );
      })}
    </>
  );
}


function ShareControls({ engine, snapshot }: { engine: VoiceEngine; snapshot: VoiceSnapshot }) {
  const { contacts } = useSessionState(contactsStore);
  const [profile, setProfile] = useState<'text' | 'motion'>('text');
  const [audio, setAudio] = useState(false);
  const { kind, error } = snapshot.sharing;
  const watching = snapshot.screens.filter(item => item.watching);
  const busy = kind === 'requesting' || kind === 'switching';
  return (
    <>
      {typeof navigator.mediaDevices?.getDisplayMedia === 'function' && <div className="groups-row">
        <label className="shell-field">Next capture
          <select value={profile} disabled={busy} onChange={event => setProfile(event.target.value === 'motion' ? 'motion' : 'text')}>
            <option value="text">Text</option><option value="motion">Motion</option>
          </select>
        </label>
        <label className="groups-visibility">
          <input type="checkbox" checked={audio} disabled={busy} onChange={event => setAudio(event.target.checked)} />
          Include computer audio
        </label>
        {busy ? <span role="status">{kind === 'switching' ? 'Sharing until you choose a new source' : 'Starting share...'}</span>
          : <button className={accent} disabled={kind === 'paused'} onClick={() => engine.share(profile, audio)}>
            {kind === 'live' || kind === 'paused' ? 'Switch source' : 'Share screen'}
          </button>}
        {(kind === 'live' || kind === 'paused') &&
          <button className={ghost} onClick={() => engine.pauseShare(kind === 'live')}>
            {kind === 'live' ? 'Pause share' : 'Resume share'}
          </button>}
        {kind !== 'idle' && kind !== 'failed' &&
          <button className={danger} onClick={() => engine.stopShare()}>Stop sharing</button>}
        {error && <span role="alert">{error}</span>}
      </div>}
      {typeof navigator.mediaDevices?.getDisplayMedia !== 'function' &&
        <p className="shell-panel__note">Screen capture is unavailable here. You can still watch shared screens.</p>}
      {snapshot.screens.length > 0 && <p className="shell-panel__note">Watching {watching.length} of {WATCH_LIMIT} possible screens. Choose a presenter below.</p>}
      <div className="groups-screens">
        {watching.map(screen => {
          const person = snapshot.participants.find(entry => entry.identity === screen.identity);
          const name = contacts.find(contact => contact.code === person?.name)?.name ?? person?.name ?? screen.identity;
          return <div key={screen.id}>
            <strong>{name}</strong>
            {screen.paused ? <p>Screen paused</p> : screen.track
              ? <SharedScreen track={screen.track} name={name} /> : <p role="status">Connecting to screen...</p>}
            <label className="shell-field">Screen quality
              <select aria-label={'Screen quality for ' + name} value={screen.quality.kind === 'saving' ? 'saving' : 'auto'}
                onChange={event => engine.screenQuality(screen.id, event.target.value === 'saving' ? 'saving' : 'auto')}>
                <option value="auto">Auto</option>
                <option value="saving">Save bandwidth</option>
              </select>
            </label>
            {screen.quality.kind === 'limited' && <span>{screen.quality.reason === 'speech'
              ? 'Reduced to protect voice' : 'Reduced after video loss'}</span>}
            {!screen.paused && screen.stats && <p className="shell-panel__note" aria-label={'Screen statistics for ' + name}>
              {[
                screen.stats.width && screen.stats.height && screen.stats.width + 'x' + screen.stats.height,
                screen.stats.fps !== undefined && screen.stats.fps + ' fps',
                screen.stats.kbps !== undefined && screen.stats.kbps + ' kbps',
                screen.stats.loss !== undefined && (100 * screen.stats.loss).toFixed(1) + '% loss',
              ].filter(Boolean).join(' / ')}
            </p>}
            {screen.hasAudio && <label className="groups-volume">Screen audio
              <input type="range" aria-label={'Screen volume for ' + name} min="0" max="100" value={screen.volume}
                onChange={event => engine.screenVolume(screen.id, event.target.valueAsNumber)} />
              {screen.volume}%
            </label>}
          </div>;
        })}
      </div>
    </>
  );
}

function resumeVideo(video: HTMLVideoElement) {
  const stream = video.srcObject;
  if (!document.hidden && stream && video.paused) void video.play().catch(() => {
    // Some browsers require a gesture even for a muted stream.
    if (video.srcObject === stream && video.paused) video.controls = true;
  });
}

function SharedScreen({ track, name }: { track: MediaStreamTrack; name: string }) {
  const ref = useRef<HTMLVideoElement>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const expanded = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    const video = ref.current!;
    const large = expanded.current!;
    const modal = dialog.current!;
    video.srcObject = new MediaStream([track]);
    const resume = () => resumeVideo(modal.open ? large : video);
    document.addEventListener('visibilitychange', resume);
    resume();
    return () => {
      document.removeEventListener('visibilitychange', resume);
      if (modal.open) modal.close();
      if (document.pictureInPictureElement === video) void document.exitPictureInPicture().catch(() => {});
      for (const element of [large, video]) {
        element.controls = false;
        element.srcObject = null;
      }
    };
  }, [track]);
  return <>
    <video ref={ref} muted autoPlay playsInline aria-label={'Screen from ' + name} />
    <button className={ghost} aria-haspopup="dialog" aria-label={'Expand screen from ' + name} onClick={() => {
      const video = ref.current!;
      if (!video.srcObject || dialog.current!.open) return;
      dialog.current!.showModal();
      expanded.current!.srcObject = video.srcObject;
      resumeVideo(expanded.current!);
    }}>Expand screen</button>
    <dialog ref={dialog} className="groups-expanded" aria-label={'Watching ' + name} onClose={event => {
      if (event.currentTarget.open || !expanded.current || !ref.current) return;
      expanded.current.srcObject = null;
      expanded.current.controls = false;
      resumeVideo(ref.current);
    }}>
      <video ref={expanded} muted autoPlay playsInline disablePictureInPicture aria-label={'Expanded screen from ' + name} />
      <button className={ghost} onClick={() => dialog.current?.close()}>Back to call</button>
    </dialog>
    {document.pictureInPictureEnabled &&
      <button className={ghost} onClick={() => void ref.current?.requestPictureInPicture().catch(() => {})}>Pop out {name}</button>}
  </>;
}
