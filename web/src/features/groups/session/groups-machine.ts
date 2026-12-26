import type { DeviceLink, GroupCommand, GroupError, GroupResponse, GroupSnapshot, SharedName } from '@/generated/protocol';
import { canRead, isChannelCommand, matchesPage } from './channel-machine';

/** Another device that may use this account. The name is what it calls itself.
 * One that was linked before devices had names has none. */
export interface LinkedDevice { publicKey: string; name?: string }

/** A private reply that only the pane that asked for it shows. That pane
 * dismisses it when it closes. */
export type Notice =
  | { kind: 'none' }
  | { kind: 'recovery'; token: string }
  /** The other devices once they are known, the last code for one more, and what
   * became of the newest code of the account: nothing once it is over. */
  | { kind: 'devices'; devices?: LinkedDevice[]; issued?: { id: string; code: string }; link?: DeviceLink }
  | { kind: 'blocks'; codes: string[]; names: SharedName[] }
  | { kind: 'invite'; token: string; groupId: string; inviteId: string };

/** Pending DM requests do not confer group membership or account privileges. */
export function hasMembership(groups: GroupSnapshot[]) {
  return groups.some(group => !group.direct || group.direct.state === 'active' || group.direct.state === 'archived');
}

function permitsDirect(groups: GroupSnapshot[], command: GroupCommand) {
  switch (command.type) {
    case 'requestDirect':
      return !groups.some(group => group.direct?.peer === command.code && group.direct.state !== 'archived') &&
        groups.some(group => !group.direct && group.id === command.groupId &&
          group.members.some(member => member.code === command.code && !member.blocked));
    case 'acceptDirect':
      return groups.some(group => group.id === command.id && group.direct?.state === 'incoming');
    case 'dismissDirect':
      return groups.some(group => group.id === command.id &&
        (group.direct?.state === 'incoming' || group.direct?.state === 'outgoing'));
    case 'endDirect':
      return groups.some(group => group.id === command.id && group.direct?.state === 'active');
    case 'eraseArchive':
      return groups.some(group => group.id === command.id && group.direct?.state === 'archived');
    default:
      return true;
  }
}

function retainedNotice(prior: Notice, groups: GroupSnapshot[]): Notice {
  switch (prior.kind) {
    case 'devices':
    case 'recovery':
      return hasMembership(groups) ? prior : { kind: 'none' };
    case 'invite':
      return groups.some(group => group.id === prior.groupId &&
        group.invites.some(invite => invite.id === prior.inviteId)) ? prior : { kind: 'none' };
    default:
      return prior;
  }
}

interface View {
  canCreateGroup?: boolean;
  /** The server lets people in with a link, and links devices with a code. */
  links?: boolean;
  groups: GroupSnapshot[];
  notice: Notice;
}

/** Gives this account another group. Seen is the choice beside it, whether the
 * members may see this device. */
type NewGroup = Extract<GroupCommand, { type: 'create' | 'redeem' }> & { seen: boolean };

/** A command with what only this browser has to know about it: what follows once
 * there is a new group. */
export type LocalCommand = GroupCommand | NewGroup;

/** The command as the server knows it. */
export function sentCommand(command: LocalCommand): GroupCommand {
  switch (command.type) {
    case 'create': return { type: 'create', name: command.name };
    case 'redeem': return { type: 'redeem', token: command.token };
    default: return command;
  }
}

/**
 * Each socket starts connecting. Challenge -> authenticating, ready -> loading.
 * Only the matching initial response reveals the view. Ready allows one request
 * at a time. Refresh keeps the previous view and never replays a mutation.
 * Commands given during a request wait in held, in the order they were given.
 * The client requests the first of them from the next ready, which checks it
 * again. Listeners see the next request and the remaining queue together,
 * so a waiting join stays visible. Withdraw takes back one that is still
 * waiting. A lost socket drops them all, and `settled` reports each one.
 * Only matching block, device and issuance commands reveal private lists or codes.
 * Socket-local snapshot zero updates ready or pending groups only. It never
 * resolves a request or reveals a new notice. A notice stays through other
 * commands and their refusals until another one replaces it, a roster shows
 * that it no longer applies, or its pane dismisses it. A refusal belongs to
 * the control that gave the command, so it never becomes a notice. Nobody asked
 * for the request that shares a name, so its refusal shows nothing at all.
 * A block list carries the names that were kept with the blocks.
 * Channel commands only accept pages for the requested channel and send nonce.
 * Matching replies carry the selected device's creation permission, and
 * whether the server knows links. Both survive pushes and pending commands.
 * Legacy servers omit them. Disconnect and account replacement discard them
 * with the roster.
 * A code for another device is never asked for without links, because an older
 * server closes the socket on a command that it does not know. The code stands
 * beside the list of devices, and a new list leaves it there. What became of it
 * always comes from the last answer, so an older list never ends a newer code.
 * This device redeems such a code on a socket of its own, so no answer here can
 * link it.
 * DM requests require a shared group and no existing pair. Only an incoming
 * request can be accepted. Dismiss applies only to pending pairs. The server
 * snapshot owns these transitions. Block replies immediately remove matching DMs.
 * End requires an active pair. Erase requires an archive. A separate archive
 * never grants consent for another pair and does not prevent a new request.
 * Only text channels with a server preference may change notification mode.
 * Matching snapshots replace preferences and counts without queuing alerts.
 * A closing socket takes no requests. Its close code picks accessChanged or
 * disconnect. Dismiss clears a notice. Recovered is terminal and requests an account switch.
 * Disconnect, invalid data, a refused list or initial failure discard the
 * entire view. Any other refusal concerns only its own command, on a linked
 * device too. The server closes the socket of a revoked device. A busy or
 * rate-limited refresh keeps the view, calls and chat, and the next refresh
 * tries again.
 * A refused relay renewal changes nothing here. It can mean that voice just
 * disconnected, which voice recovery handles. Snapshots and policy closes
 * report lost access.
 * Failed is terminal for this socket. The connection machine decides whether
 * another one follows, and what stays on screen until then.
 */
export type GroupsState =
  | { kind: 'connecting' }
  | { kind: 'authenticating' }
  | { kind: 'loading'; requestId: number }
  | { kind: 'recovered'; publicKey: string }
  | ({ kind: 'ready' } & View)
  | ({ kind: 'pending'; requestId: number; command: LocalCommand; held: readonly LocalCommand[] } & View)
  | { kind: 'failed'; error: GroupError | 'connection' | 'accessChanged' };

export type GroupsEvent =
  | { kind: 'challenge' }
  | { kind: 'request'; requestId: number; command: LocalCommand }
  | { kind: 'hold' | 'withdraw'; command: LocalCommand }
  | { kind: 'response'; response: GroupResponse; linked?: boolean }
  | { kind: 'dismiss' }
  | { kind: 'disconnect' | 'accessChanged' };

export function transition(state: GroupsState, event: GroupsEvent): GroupsState {
  const next = advance(state, event);
  if (next === state || (next.kind !== 'ready' && next.kind !== 'pending')) return next;
  const known = state.kind === 'ready' || state.kind === 'pending' ? state : undefined;
  const told = event.kind === 'response' && event.response.requestId !== 0 ? event : undefined;
  const canCreateGroup = told?.response.canCreateGroup === undefined ? known?.canCreateGroup : !told.linked && told.response.canCreateGroup;
  const links = told?.response.links ?? known?.links;
  if (next.canCreateGroup === canCreateGroup && next.links === links) return next;
  return { ...next, ...(canCreateGroup !== undefined && { canCreateGroup }), ...(links !== undefined && { links }) };
}

function advance(state: GroupsState, event: GroupsEvent): GroupsState {
  if (state.kind === 'failed' || state.kind === 'recovered') return state;
  switch (event.kind) {
    case 'challenge':
      return state.kind === 'connecting' ? { kind: 'authenticating' } : state;
    case 'request': {
      const { requestId, command } = event;
      if (state.kind === 'authenticating' && command.type === 'list') {
        return { kind: 'loading', requestId };
      }
      if (state.kind !== 'ready') return state;
      if (command.type === 'create' && state.canCreateGroup === false) return state;
      if (command.type === 'issueDeviceLink' && !state.links) return state;
      if (!permitsDirect(state.groups, command)) return state;
      if (command.type === 'setNotifications' && !state.groups.some(group =>
        group.id === command.groupId && (!group.direct || group.direct.state === 'active') &&
        group.channels.some(channel => channel.id === command.channelId && channel.kind === 'text' &&
          channel.notificationMode !== undefined && channel.notificationMode !== command.mode))) return state;
      if (isChannelCommand(command) && !canRead(state.groups, command)) return state;
      return { kind: 'pending', requestId, command, held: [], groups: state.groups, notice: state.notice };
    }
    case 'hold':
      return state.kind === 'pending' && state.command !== event.command && !state.held.includes(event.command)
        ? { ...state, held: [...state.held, event.command] } : state;
    case 'withdraw':
      return state.kind === 'pending' && state.held.includes(event.command)
        ? { ...state, held: state.held.filter(command => command !== event.command) } : state;
    case 'response': {
      const { requestId, result } = event.response;
      if (requestId === 0) {
        return (state.kind === 'ready' || state.kind === 'pending') &&
          result.type === 'ok' && result.reply.type === 'snapshot'
          ? { ...state, groups: result.reply.groups, notice: retainedNotice(state.notice, result.reply.groups) } : state;
      }
      if ((state.kind !== 'loading' && state.kind !== 'pending') || state.requestId !== requestId) {
        return state;
      }
      if (state.kind === 'pending' && state.command.type === 'refreshVoice') {
        if (result.type === 'ok' && result.reply.type !== 'voiceRefreshed') return { kind: 'failed', error: 'connection' };
        return { kind: 'ready', groups: state.groups, notice: state.notice };
      }
      if (result.type === 'error') {
        const busy = result.error === 'unavailable' || result.error === 'rateLimited';
        if (state.kind === 'loading' || (state.command.type === 'list' && !busy)) {
          return { kind: 'failed', error: result.error };
        }
        return { kind: 'ready', groups: state.groups, notice: state.notice };
      }
      const command = state.kind === 'pending' ? state.command.type : 'list';
      if (['requestDirect', 'acceptDirect', 'dismissDirect', 'endDirect', 'eraseArchive', 'setNotifications', 'setProfile'].includes(command) &&
          result.reply.type !== 'snapshot') {
        return { kind: 'failed', error: 'connection' };
      }
      if (state.kind === 'pending' && isChannelCommand(state.command)) {
        if (!matchesPage(state.command, result.reply)) return { kind: 'failed', error: 'connection' };
        return { kind: 'ready', groups: state.groups, notice: state.notice };
      }
      if (result.reply.type === 'messages') return { kind: 'failed', error: 'connection' };
      if (result.reply.type === 'voiceRefreshed') return { kind: 'failed', error: 'connection' };
      if (result.reply.type === 'voiceJoined') {
        if (state.kind !== 'pending' || state.command.type !== 'joinVoice' ||
            state.command.channelId !== result.reply.channelId || state.command.groupId !== result.reply.groupId ||
            !result.reply.token) return { kind: 'failed', error: 'connection' };
        return { kind: 'ready', groups: state.groups, notice: state.notice };
      }
      if (command === 'joinVoice' || (command === 'leaveVoice' && result.reply.type !== 'snapshot')) {
        return { kind: 'failed', error: 'connection' };
      }
      if (result.reply.type === 'recovered') {
        if (command !== 'recover' || event.linked) return { kind: 'failed', error: 'connection' };
        return { kind: 'recovered', publicKey: result.reply.publicKey };
      }
      if (result.reply.type === 'recoveryIssued') {
        if (state.kind !== 'pending' || command !== 'issueRecovery') return { kind: 'failed', error: 'connection' };
        return { kind: 'ready', groups: state.groups, notice: { kind: 'recovery', token: result.reply.token } };
      }
      if (command === 'recover' || command === 'issueRecovery') return { kind: 'failed', error: 'connection' };
      const blockCommand = state.kind === 'pending' && ['block', 'unblock', 'listBlocks'].includes(command);
      if (result.reply.type === 'blocks') {
        if (!blockCommand) return { kind: 'failed', error: 'connection' };
        const { codes, names = [] } = result.reply;
        const groups = state.groups.filter(group => !group.direct || !codes.includes(group.direct.peer)).map(group => ({
          ...group,
          members: group.members.map(member => {
            const blocked = codes.includes(member.code);
            // A blocked physical signer can belong to a different account.
            // Only the next server snapshot can safely restore those links.
            const hidden = blocked || command === 'block';
            const updated = { ...member, blocked, online: member.online && !hidden };
            if (hidden) delete updated.voiceChannelId;
            return updated;
          }),
        }));
        return { kind: 'ready', groups, notice: { kind: 'blocks', codes, names } };
      }
      if (blockCommand) return { kind: 'failed', error: 'connection' };
      const deviceCommand = state.kind === 'pending' && ['revokeDevice', 'listDevices'].includes(state.command.type);
      const shown = state.kind === 'pending' && state.notice.kind === 'devices' ? state.notice : undefined;
      if (result.reply.type === 'devices') {
        if (!deviceCommand) return { kind: 'failed', error: 'connection' };
        const { publicKeys, names = [], link } = result.reply;
        const devices = publicKeys.map((publicKey): LinkedDevice => {
          const name = names.find(item => item.publicKey === publicKey)?.name;
          return { publicKey, ...(name && { name }) };
        });
        return { kind: 'ready', groups: state.groups, notice: { kind: 'devices', devices, ...(shown?.issued && { issued: shown.issued }), ...(link && { link }) } };
      }
      if (deviceCommand) return { kind: 'failed', error: 'connection' };
      if (result.reply.type === 'deviceLinkIssued' && state.kind === 'pending' && command === 'issueDeviceLink') {
        const { id, code } = result.reply;
        return { kind: 'ready', groups: state.groups, notice: { ...shown, kind: 'devices', issued: { id, code }, link: { id } } };
      }
      if (command === 'issueDeviceLink' || result.reply.type === 'deviceLinkIssued' || result.reply.type === 'deviceLinked') {
        return { kind: 'failed', error: 'connection' };
      }
      const { groups } = result.reply;
      if (state.kind === 'loading') return { kind: 'ready', groups, notice: { kind: 'none' } };
      if (state.command.type === 'createInvite' && result.reply.type === 'inviteCreated') {
        const { token, inviteId } = result.reply;
        return { kind: 'ready', groups, notice: { kind: 'invite', token, inviteId, groupId: state.command.groupId } };
      }
      return { kind: 'ready', groups, notice: retainedNotice(state.notice, groups) };
    }
    case 'dismiss':
      return state.kind === 'ready' || state.kind === 'pending' ? { ...state, notice: { kind: 'none' } } : state;
    case 'accessChanged':
      return { kind: 'failed', error: 'accessChanged' };
    case 'disconnect':
      return { kind: 'failed', error: 'connection' };
  }
}
