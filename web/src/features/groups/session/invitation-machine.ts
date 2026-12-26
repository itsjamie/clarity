import type { Offer, Previewed } from '../api/preview-invitation';

/** How an attempt to join ended. A problem is in words, and trying again may
 * help. */
export type Entry =
  | { kind: 'joined' | 'member'; groupId?: string }
  | { kind: 'gone' }
  | { kind: 'refused' }
  | { kind: 'problem'; problem: string };

/** What asking where an invitation leads can find out. */
export type Found = Previewed | { kind: 'member'; groupId?: string };

/**
 * An invitation that someone opened, until it led into its group.
 *
 * Looking asks the server where it leads. Only the answer with the ticket of
 * the last question counts. Unreached had no useful answer, and all there is to
 * do is to look again. Offered shows the group, and beside the button why the
 * last attempt failed, until something changes. Joining holds the ticket of one
 * attempt, so a double click cannot start a second one, and an answer to
 * another attempt changes nothing. It may take a profile and a connection
 * first. Refused is a group that does not let this person in.
 *
 * Gone, refused, member and joined are terminal. Gone is a code that works for
 * nobody. Member was in the group before: the server says so without using up
 * the code, or this browser remembers where a used one led. Both of the last
 * two name the group if it could be told. Joined keeps the offer, because the
 * page still shows it until the group opens.
 */
export type Invitation =
  | { kind: 'looking'; ticket: symbol }
  | { kind: 'unreached'; why: 'offline' | 'busy' }
  | { kind: 'offered'; offer: Offer; problem?: string }
  | { kind: 'joining'; offer: Offer; ticket: symbol }
  | { kind: 'refused'; offer: Offer }
  | { kind: 'gone' }
  | { kind: 'member'; offer?: Offer; groupId?: string }
  | { kind: 'joined'; offer: Offer; groupId?: string };

export type InvitationEvent =
  | { kind: 'look' | 'join'; ticket: symbol }
  | { kind: 'found'; ticket: symbol; found: Found }
  | { kind: 'settle'; ticket: symbol; entry: Entry }
  | { kind: 'edited' };

export function invitationTransition(state: Invitation, event: InvitationEvent): Invitation {
  switch (event.kind) {
    case 'look':
      return state.kind === 'looking' || state.kind === 'unreached' ? { kind: 'looking', ticket: event.ticket } : state;
    case 'found':
      return state.kind === 'looking' && state.ticket === event.ticket ? event.found : state;
    case 'join':
      return state.kind === 'offered' ? { kind: 'joining', offer: state.offer, ticket: event.ticket } : state;
    case 'settle': {
      if (state.kind !== 'joining' || state.ticket !== event.ticket) return state;
      const { offer } = state;
      const { entry } = event;
      if (entry.kind === 'gone') return entry;
      return entry.kind === 'problem' ? { kind: 'offered', offer, problem: entry.problem } : { ...entry, offer };
    }
    case 'edited':
      return state.kind === 'offered' && state.problem ? { kind: 'offered', offer: state.offer } : state;
  }
}
