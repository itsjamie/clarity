import type { GroupCommand, GroupError, GroupResponse, GroupSnapshot } from '@/generated/protocol';

type Notice =
  | { kind: 'none' }
  | { kind: 'devices'; publicKeys: string[] }
  | { kind: 'error'; error: GroupError }
  | { kind: 'invite'; token: string; groupId: string; inviteId: string };

interface View {
  groups: GroupSnapshot[];
  notice: Notice;
}

/**
 * Each socket starts connecting. Challenge -> authenticating, ready -> loading.
 * Only the matching initial response reveals the view. Ready allows one request
 * at a time. Refresh keeps the previous view and never replays a mutation.
 * Only a device command can show device keys. Dismiss clears a notice.
 * Disconnect, invalid data, linked access denial or initial failure discard
 * the entire view. Failed is terminal for this socket. Retry starts a new one.
 */
export type GroupsState =
  | { kind: 'connecting' }
  | { kind: 'authenticating' }
  | { kind: 'loading'; requestId: number }
  | ({ kind: 'ready' } & View)
  | ({ kind: 'pending'; requestId: number; command: GroupCommand } & View)
  | { kind: 'failed'; error: GroupError | 'connection' };

export type GroupsEvent =
  | { kind: 'challenge' }
  | { kind: 'request'; requestId: number; command: GroupCommand }
  | { kind: 'response'; response: GroupResponse; linked?: boolean }
  | { kind: 'dismiss' }
  | { kind: 'disconnect' };

export function transition(state: GroupsState, event: GroupsEvent): GroupsState {
  if (state.kind === 'failed') return state;
  switch (event.kind) {
    case 'challenge':
      return state.kind === 'connecting' ? { kind: 'authenticating' } : state;
    case 'request': {
      const { requestId, command } = event;
      if (state.kind === 'authenticating' && command.type === 'list') {
        return { kind: 'loading', requestId };
      }
      if (state.kind !== 'ready') return state;
      return {
        kind: 'pending', requestId, command, groups: state.groups,
        notice: command.type === 'list' ? state.notice : { kind: 'none' },
      };
    }
    case 'response': {
      const { requestId, result } = event.response;
      if ((state.kind !== 'loading' && state.kind !== 'pending') || state.requestId !== requestId) {
        return state;
      }
      if (result.type === 'error') {
        if (state.kind === 'loading' || state.command.type === 'list' || (event.linked && result.error === 'forbidden')) {
          return { kind: 'failed', error: result.error };
        }
        return { kind: 'ready', groups: state.groups, notice: { kind: 'error', error: result.error } };
      }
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
        } else if (prior.kind === 'error' || (prior.kind === 'devices' && groups.length > 0) || (prior.kind === 'invite' &&
          groups.some(group => group.id === prior.groupId &&
            group.invites.some(invite => invite.id === prior.inviteId)))) {
          notice = prior;
        }
      }
      return { kind: 'ready', groups, notice };
    }
    case 'dismiss':
      return state.kind === 'ready' ? { ...state, notice: { kind: 'none' } } : state;
    case 'disconnect':
      return { kind: 'failed', error: 'connection' };
  }
}
