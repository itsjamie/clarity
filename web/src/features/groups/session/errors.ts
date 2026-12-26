import type { GroupError } from '@/generated/protocol';
import type { Outcome } from './command-outcome';
import type { Connection } from './connection-machine';
import type { LocalCommand } from './groups-machine';
import type { CallEnd } from './voice-session-machine';

type Failure = Extract<Connection, { kind: 'failed' }>['error'];

/** Why groups are not on screen at all. */
export function explainFailure(failure: Failure) {
  switch (failure) {
    case 'disabled': return 'Groups aren’t turned on for this server. Whoever runs the server turns them on. Then they appear here by themselves.';
    case 'accessChanged': return 'Your access changed, so the server closed the connection.';
    case 'forbidden': return 'This device has no access to these groups. See Linked devices in the settings.';
    default: return 'Your groups couldn’t be loaded. Try again. If it keeps happening, reload the page.';
  }
}

/** What happened to a call, what to do about it, and the button that joins once
 * more. Nobody joins a call again that never began. The desktop uses the same
 * words. */
export const callEnds: Record<CallEnd, { title: string; text: string; retry: 'Try again' | 'Join again' | 'Reload page' }> = {
  full: { title: 'This call is full', text: 'Try again when someone leaves.', retry: 'Try again' },
  otherDevice: { title: 'You’re in a call on another device', text: 'Leave it there first, then join here.', retry: 'Try again' },
  tooManyTries: { title: 'Too many tries', text: 'Wait a moment, then try again.', retry: 'Try again' },
  unavailable: { title: 'Calls aren’t working right now', text: 'Try again in a moment. If this keeps happening, ask whoever runs the server to check it.', retry: 'Try again' },
  refused: { title: 'You can’t join this call', text: 'Check with the group’s owner whether you still have access.', retry: 'Try again' },
  notConnected: { title: 'Couldn’t connect to the call', text: 'Your network may be blocking calls. Check your connection, then try again.', retry: 'Try again' },
  lost: { title: 'The call was lost', text: 'Check your connection, then join again.', retry: 'Join again' },
  removed: { title: 'The call ended', text: 'The channel is gone, or you no longer have access to it.', retry: 'Join again' },
  forwardingRequired: { title: 'This server needs forwarding', text: 'Update the server for peer-to-peer calls or turn on Always relay through my server in Settings.', retry: 'Try again' },
  outdated: { title: 'This page is out of date', text: 'The server was updated. Reload the page to join.', retry: 'Reload page' },
};

export const refusals: Record<GroupError, string> = {
  invalid: 'That didn’t work. Check what you entered and try again.',
  forbidden: 'You don’t have permission to do that. Check with the group owner.',
  notFound: 'That’s no longer there. It may have just been removed.',
  conflict: 'Something changed in the meantime. Check it and try again.',
  limitReached: 'The server’s limit has been reached.',
  invalidInvite: 'That invitation doesn’t work. Ask for a new one.',
  unavailable: 'The server is busy. Try again in a moment.',
  rateLimited: 'Too many requests. Wait a moment before trying again.',
  busy: 'The server is busy with other files. Try again in a moment.',
  accountFull: 'Your space for voice messages and videos is full. Delete one first, or wait until one expires.',
  serverFull: 'The server has no space for voice messages and videos right now. Try again later.',
};

/** Why nobody can add one more to a message. Joining those that are there still works. */
export const tooManyReactions = '20 different reactions are the most';

/** For a server from before devices were linked with a code. */
export const noLinks = 'This server can’t link devices with a code yet. Whoever runs it can update it.';

/** Groups, friends and calls need a profile, and this browser would not keep one. */
export const noProfile = 'This browser couldn’t save your profile. Leave private browsing, or use another browser.';

/** Words for the few commands where a general reason would puzzle someone. */
const name = 'Use a name of up to 48 characters.';
const taken = 'There is already a channel with that name.';
const recovery = 'This code doesn’t work. Only the newest one does, and only once.';
const reacting = { invalid: 'The server doesn’t know this emoji.', limitReached: tooManyReactions + '.',
  conflict: 'This message changed in the meantime.', notFound: 'This message was deleted.' };
const specific: Partial<Record<LocalCommand['type'], Partial<Record<GroupError, string>>>> = {
  create: { invalid: name, forbidden: 'Only the person chosen by whoever runs this server can create groups.' },
  rename: { invalid: name },
  createChannel: { invalid: name, conflict: taken, limitReached: 'A group can have up to 32 channels.' },
  renameChannel: { invalid: name, conflict: taken },
  createInvite: { limitReached: 'A group can have up to 32 open invitations. Revoke one first.' },
  redeem: { conflict: 'You’re already in this group.', forbidden: 'You can’t join this group.', limitReached: 'This group is full, or you’re in too many groups.' },
  recover: { invalid: recovery, invalidInvite: recovery, forbidden: recovery },
  issueDeviceLink: { forbidden: 'Join a group or accept a direct message first. Then there is something to share with another device.' },
  redeemDeviceLink: {
    invalid: 'This is the code of this device. Enter it on the other one.',
    // A recovery took the account of this very device to the other one.
    forbidden: 'The other device recovered the account of this one. Replace your identity in the settings under Profile, then use the code again.',
    invalidInvite: 'This code no longer works. Each one works once, for 10 minutes. Make a new one on the other device.',
    limitReached: 'The other device is linked with 8 devices already. Remove one there first.',
  },
  requestDirect: { forbidden: 'You can’t message this person right now.', conflict: 'There is already a request between you two.' },
  block: { limitReached: 'You can block up to 64 people. Unblock someone first.' },
  searchMessages: { invalid: 'That search isn’t allowed. Try up to 128 characters.' },
  postMessage: { notFound: 'The message you answered changed or is gone.' },
  editMessage: { conflict: 'This message changed in the meantime.', notFound: 'This message was deleted.' },
  deleteMessage: { conflict: 'This message changed in the meantime.', notFound: 'This message was already deleted.' },
  react: reacting,
  setReaction: reacting,
};

/** For the commands that do no harm when they arrive twice, so there is nothing
 * to check before trying again. */
const resent: Partial<Record<LocalCommand['type'], string>> = {
  issueDeviceLink: 'The connection was lost on the way. Try again.',
  // The code stays good for the first device that used it.
  redeemDeviceLink: 'The connection was lost on the way. Try again with the same code.',
};

/** What to tell someone about a command of theirs that did not work out. */
export function explain(command: Pick<LocalCommand, 'type'>, outcome: Exclude<Outcome, { kind: 'done' }>) {
  switch (outcome.kind) {
    case 'refused': return specific[command.type]?.[outcome.error] ?? refusals[outcome.error];
    case 'unconfirmed': return resent[command.type] ?? 'The connection was lost before the server confirmed this. Check whether it worked before trying again.';
    case 'unsent': return unsent[outcome.reason];
  }
}

const unsent: Record<Extract<Outcome, { kind: 'unsent' }>['reason'], string> = {
  offline: 'The server couldn’t be reached. Try again once you’re connected.',
  stale: 'This is no longer possible. Your groups just changed.',
  withdrawn: 'This is no longer possible. Your groups just changed.',
  outdated: noLinks,
  noProfile,
};
