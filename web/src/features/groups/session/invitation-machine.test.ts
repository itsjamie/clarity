import { invitationTransition, type Entry, type Invitation, type InvitationEvent } from './invitation-machine';

const first = Symbol('first');
const second = Symbol('second');
const offer = { id: 'offered', group: 'Weekend crew', members: 5, full: false, from: 'Mara' };
const start: Invitation = { kind: 'looking', ticket: first };
const offered: Invitation = { kind: 'offered', offer };
const joining: Invitation = { kind: 'joining', offer, ticket: first };
const settle = (entry: Entry, ticket = first) => invitationTransition(joining, { kind: 'settle', ticket, entry });

it('shows what the server says, but only to the last question', () => {
  const again = invitationTransition(start, { kind: 'look', ticket: second });
  expect(again).toEqual({ kind: 'looking', ticket: second });
  expect(invitationTransition(again, { kind: 'found', ticket: first, found: { kind: 'gone' } })).toBe(again);
  expect(invitationTransition(again, { kind: 'found', ticket: second, found: { kind: 'offered', offer } })).toEqual(offered);
  expect(invitationTransition(start, { kind: 'found', ticket: first, found: { kind: 'gone' } })).toEqual({ kind: 'gone' });
  expect(invitationTransition(start, { kind: 'found', ticket: first, found: { kind: 'member', groupId: 'g' } })).toEqual({ kind: 'member', groupId: 'g' });
});

it('looks again after no answer', () => {
  const unreached = invitationTransition(start, { kind: 'found', ticket: first, found: { kind: 'unreached', why: 'offline' } });
  expect(unreached).toEqual({ kind: 'unreached', why: 'offline' });
  expect(invitationTransition(unreached, { kind: 'join', ticket: second })).toBe(unreached);
  expect(invitationTransition(unreached, { kind: 'look', ticket: second })).toEqual({ kind: 'looking', ticket: second });
});

it('joins once, however often the button is pressed', () => {
  const once = invitationTransition(offered, { kind: 'join', ticket: first });
  expect(once).toEqual(joining);
  expect(invitationTransition(once, { kind: 'join', ticket: second })).toBe(once);
  expect(settle({ kind: 'joined', groupId: 'g' }, second)).toBe(joining);
  expect(settle({ kind: 'joined', groupId: 'g' })).toEqual({ kind: 'joined', offer, groupId: 'g' });
});

it('keeps the offer beside a problem until something changes', () => {
  const failed = settle({ kind: 'problem', problem: 'No connection.' });
  expect(failed).toEqual({ kind: 'offered', offer, problem: 'No connection.' });
  expect(invitationTransition(failed, { kind: 'edited' })).toEqual(offered);
  expect(invitationTransition(failed, { kind: 'join', ticket: second })).toEqual({ kind: 'joining', offer, ticket: second });
  expect(invitationTransition(offered, { kind: 'edited' })).toBe(offered);
});

it('ends where no other attempt can help', () => {
  const ends = [settle({ kind: 'gone' }), settle({ kind: 'refused' }), settle({ kind: 'member', groupId: 'g' }), settle({ kind: 'joined' })];
  expect(ends).toEqual([{ kind: 'gone' }, { kind: 'refused', offer }, { kind: 'member', offer, groupId: 'g' }, { kind: 'joined', offer }]);
  const events: InvitationEvent[] = [
    { kind: 'look', ticket: second }, { kind: 'join', ticket: second }, { kind: 'edited' },
    { kind: 'found', ticket: first, found: { kind: 'offered', offer } }, { kind: 'settle', ticket: first, entry: { kind: 'joined' } },
  ];
  for (const end of ends) for (const event of events) expect(invitationTransition(end, event)).toBe(end);
});

it('asks nothing more while joining', () => {
  expect(invitationTransition(joining, { kind: 'look', ticket: second })).toBe(joining);
  expect(invitationTransition(offered, { kind: 'look', ticket: second })).toBe(offered);
});
