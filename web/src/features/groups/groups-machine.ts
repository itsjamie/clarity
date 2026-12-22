import type { GroupCommand, GroupError, GroupResponse, GroupSnapshot } from '@/generated/protocol';
import { canRead, isChannelCommand, matchesPage } from './channel-machine';

type Notice =
  | { kind: 'none' }
  | { kind: 'recovery'; token: string }
  | { kind: 'devices'; publicKeys: string[] }
  | { kind: 'blocks'; codes: string[] }
  | { kind: 'error'; error: GroupError }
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
  groups: GroupSnapshot[];
  notice: Notice;
}

// The local origin belongs to the pending request only. Both forms
// serialize as the same list command.
export type LocalCommand = GroupCommand | { type: 'list'; source: 'manual' };

/**
 * Each socket starts connecting. Challenge -> authenticating, ready -> loading.
 * Only the matching initial response reveals the view. Ready allows one request
 * at a time. Refresh keeps the previous view and never replays a mutation.
 * Pending can hold one command chosen during an automatic read. The client
 * requests it from the next ready, which checks it again. A lost socket
 * drops it, except that an unsent post becomes an explicit retry.
 * Only the matching manual list reply forces a latest-page reread.
 * Only matching block, device and issuance commands reveal private lists or codes.
 * Socket-local snapshot zero updates ready or pending groups only. It never
 * resolves a request or reveals a new notice. Voice commands, which recovery
 * can send by itself, and channel commands preserve notices. Channel commands only accept pages for the requested channel and send nonce.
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
 * device too. The server closes the socket of a revoked device. A busy or rate-limited refresh keeps the view, calls and
 * chat, and the next refresh tries again. Only a manual one shows the error.
 * A refused relay renewal changes nothing here. It can mean that voice just
 * disconnected, which voice recovery handles. Snapshots and policy closes
 * report lost access.
 * Failed is terminal for this socket. Retry starts a new one.
 */
export type GroupsState =
  | { kind: 'connecting' }
  | { kind: 'authenticating' }
  | { kind: 'loading'; requestId: number }
  | { kind: 'recovered'; publicKey: string }
  | ({ kind: 'ready' } & View)
  | ({ kind: 'pending'; requestId: number; command: LocalCommand; held?: LocalCommand } & View)
  | { kind: 'failed'; error: GroupError | 'connection' | 'accessChanged' };

export type GroupsEvent =
  | { kind: 'challenge' }
  | { kind: 'request'; requestId: number; command: LocalCommand }
  | { kind: 'hold'; command: LocalCommand }
  | { kind: 'response'; response: GroupResponse; linked?: boolean }
  | { kind: 'dismiss' }
  | { kind: 'disconnect' | 'accessChanged' };

export function transition(state: GroupsState, event: GroupsEvent): GroupsState {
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
      if (!permitsDirect(state.groups, command)) return state;
      if (command.type === 'setNotifications' && !state.groups.some(group =>
        group.id === command.groupId && (!group.direct || group.direct.state === 'active') &&
        group.channels.some(channel => channel.id === command.channelId && channel.kind === 'text' &&
          channel.notificationMode !== undefined && channel.notificationMode !== command.mode))) return state;
      if (isChannelCommand(command) && !canRead(state.groups, command)) return state;
      return {
        kind: 'pending', requestId, command, groups: state.groups,
        notice: isChannelCommand(command) || ['list', 'refreshVoice', 'joinVoice', 'leaveVoice', 'setNotifications'].includes(command.type) ? state.notice : { kind: 'none' },
      };
    }
    case 'hold':
      return state.kind === 'pending' && !state.held ? { ...state, held: event.command } : state;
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
        if (state.kind === 'pending' && state.command.type === 'joinVoice') {
          return { kind: 'ready', groups: state.groups, notice: state.notice };
        }
        if (state.kind === 'pending' && state.command.type === 'list' &&
            (result.error === 'unavailable' || result.error === 'rateLimited')) {
          return { kind: 'ready', groups: state.groups,
            notice: 'source' in state.command ? { kind: 'error', error: result.error } : state.notice };
        }
        if (state.kind === 'loading' || state.command.type === 'list') {
          return { kind: 'failed', error: result.error };
        }
        // Recovery leaves by itself, so its refusal must not replace a code.
        const kept = state.command.type === 'leaveVoice' && state.notice.kind !== 'none';
        return { kind: 'ready', groups: state.groups, notice: kept ? state.notice : { kind: 'error', error: result.error } };
      }
      const command = state.kind === 'pending' ? state.command.type : 'list';
      if (['requestDirect', 'acceptDirect', 'dismissDirect', 'endDirect', 'eraseArchive', 'setNotifications'].includes(command) &&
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
        const { codes } = result.reply;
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
        return { kind: 'ready', groups, notice: { kind: 'blocks', codes } };
      }
      if (blockCommand) return { kind: 'failed', error: 'connection' };
      const deviceCommand = state.kind === 'pending' && ['linkDevice', 'revokeDevice', 'listDevices'].includes(state.command.type);
      if (result.reply.type === 'devices') {
        if (!deviceCommand) return { kind: 'failed', error: 'connection' };
        return { kind: 'ready', groups: state.groups, notice: { kind: 'devices', publicKeys: result.reply.publicKeys } };
      }
      if (deviceCommand) return { kind: 'failed', error: 'connection' };
      const { groups } = result.reply;
      let notice: Notice = { kind: 'none' };
      if (state.kind === 'pending') {
        const prior = state.notice;
        if (state.command.type === 'createInvite' && result.reply.type === 'inviteCreated') {
          notice = {
            kind: 'invite', token: result.reply.token,
            groupId: state.command.groupId, inviteId: result.reply.inviteId,
          };
        } else {
          notice = retainedNotice(prior, groups);
        }
      }
      return { kind: 'ready', groups, notice };
    }
    case 'dismiss':
      return state.kind === 'ready' || state.kind === 'pending' ? { ...state, notice: { kind: 'none' } } : state;
    case 'accessChanged':
      return { kind: 'failed', error: 'accessChanged' };
    case 'disconnect':
      return { kind: 'failed', error: 'connection' };
  }
}
