import type { GroupSnapshot } from '@/generated/protocol';
import { identityStore } from '@/lib/presence/presence-service';
import { forgetLinkCode } from '@/lib/storage/session-storage';
import { previewInvitation, type Offer } from '../api/preview-invitation';
import type { Outcome } from './command-outcome';
import { explain, explainFailure } from './errors';
import type { GroupsSession } from './groups-session';
import { invitationTransition, type Entry, type Found, type Invitation, type InvitationEvent } from './invitation-machine';
import { recallInvitation, rememberInvitation } from './used-invitations';

type Session = Pick<GroupsSession, 'getSnapshot' | 'subscribe' | 'retry' | 'send' | 'report' | 'appear'>;

/** One invitation on screen: asks where it leads, and then does everything
 * that joining takes, up to a profile and a connection. The machine decides. */
export class InvitationControl {
  #state: Invitation = { kind: 'looking', ticket: Symbol() };
  readonly #listeners = new Set<() => void>();

  constructor(private readonly session: Session, private readonly code: string) {}

  getSnapshot = () => this.#state;
  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  #apply(event: InvitationEvent) {
    const next = invitationTransition(this.#state, event);
    if (next === this.#state) return;
    this.#state = next;
    this.#listeners.forEach(listener => listener());
  }

  /** Asks where it leads. The returned function stops that. */
  look = () => {
    const ticket = Symbol();
    const asking = new AbortController();
    this.#apply({ kind: 'look', ticket });
    void this.#find(asking.signal).then(found => this.#apply({ kind: 'found', ticket, found }));
    return () => asking.abort();
  };

  async #find(signal: AbortSignal): Promise<Found> {
    const found = await previewInvitation(this.code, signal);
    const groupId = found.kind === 'gone' && await recallInvitation(this.code);
    if (!groupId) return found;
    // It let this browser in, and the group may still be there.
    await identityStore.load();
    const groups = await this.#groups();
    return groups?.some(group => group.id === groupId) ? { kind: 'member', groupId } : found;
  }

  /** The name is for a browser that has none yet. Resolves to the way in if it
   * worked and someone still looks. */
  join = async (seen: boolean, name?: string) => {
    if (this.#state.kind !== 'offered') return;
    const ticket = Symbol();
    const { offer } = this.#state;
    this.#apply({ kind: 'join', ticket });
    const entry = await this.#enter(offer, seen, name);
    this.#apply({ kind: 'settle', ticket, entry });
    return entry.kind === 'joined' && this.#listeners.size > 0 ? entry : undefined;
  };

  /** Something changed, so the last problem says nothing any more. */
  edited = () => this.#apply({ kind: 'edited' });

  async #enter(offer: Offer, seen: boolean, name?: string): Promise<Entry> {
    const command = { type: 'redeem', token: this.code, seen } as const;
    /** The app says it instead when this is no longer on screen. */
    const failed = (outcome: Exclude<Outcome, { kind: 'done' }>, entry = problem(explain(command, outcome))) => {
      if (this.#listeners.size === 0) this.session.report(command, outcome);
      return entry;
    };
    try {
      if (identityStore.getSnapshot().status !== 'ready') await identityStore.create(name);
      else if (name) identityStore.setDisplayName(name);
    } catch {
      return failed({ kind: 'unsent', reason: 'noProfile' });
    }
    const before = await this.#groups();
    if (!before) return failed({ kind: 'unsent', reason: 'offline' }, this.#trouble());
    const outcome = await this.session.send(command);
    const found = (groups: GroupSnapshot[] | undefined) => groups?.find(group => !group.direct && before.every(({ id }) => id !== group.id));
    if (outcome.kind === 'done') return this.#joined(found(this.session.getSnapshot().roster));
    if (outcome.kind === 'unconfirmed') {
      // The answer was lost. Only the next roster tells whether it worked, and
      // an invitation that was not used can be used again.
      const group = found(await this.#groups());
      if (!group) return failed(outcome, problem('The connection was lost before you were in. Try again.'));
      if (seen) this.session.appear(group.id);
      return this.#joined(group);
    }
    if (outcome.kind === 'refused') {
      switch (outcome.error) {
        case 'conflict': return failed(outcome, { kind: 'member', ...(offer.id && { groupId: offer.id }) });
        case 'invalidInvite': {
          // It is used up, and maybe by this person: the link was open in two
          // tabs, or the answer to an earlier attempt got lost.
          const groupId = offer.id ?? await recallInvitation(this.code);
          if (!groupId || !before.some(({ id }) => id === groupId)) return failed(outcome, { kind: 'gone' });
          void rememberInvitation(this.code, groupId);
          return failed({ kind: 'refused', error: 'conflict' }, { kind: 'member', groupId });
        }
        case 'forbidden': return failed(outcome, { kind: 'refused' });
        case 'limitReached': {
          // One word for two limits, and the group can have filled up since.
          const now = await previewInvitation(this.code);
          const full = now.kind === 'offered' ? now.offer.full : undefined;
          return failed(outcome, full === undefined ? undefined : problem(full ? fullOf(offer.from) : tooMany));
        }
      }
    }
    return failed(outcome);
  }

  #joined(group?: GroupSnapshot): Entry {
    // A tab that was opened by its link needs the code no longer.
    forgetLinkCode('group');
    if (group) void rememberInvitation(this.code, group.id);
    return { kind: 'joined', ...idOf(group) };
  }

  /** The groups of this account once they are known. Nothing when the next
   * attempt to connect fails, or when there is nobody to connect as. */
  #groups(): Promise<GroupSnapshot[] | undefined> {
    const { session } = this;
    // Do not sit out the delay after a lost connection.
    session.retry();
    const { connection } = session.getSnapshot();
    const attempt = 'attempt' in connection ? connection.attempt : 0;
    return new Promise(resolve => {
      const look = () => {
        const { account, connection: now, roster } = session.getSnapshot();
        const over = account.kind === 'none' || account.kind === 'invalid' || now.kind === 'failed' || ('attempt' in now && now.attempt > attempt);
        if (now.kind !== 'online' && !over) return;
        leave();
        resolve(now.kind === 'online' ? roster : undefined);
      };
      const leave = session.subscribe(look);
      look();
    });
  }

  #trouble() {
    const { connection } = this.session.getSnapshot();
    return connection.kind === 'failed' ? problem(explainFailure(connection.error)) : undefined;
  }
}

const problem = (words: string): Entry => ({ kind: 'problem', problem: words });
const idOf = (group?: GroupSnapshot) => group && { groupId: group.id };

const fullOf = (from = 'whoever invited you') => 'This group is full. Ask ' + from + ' to make room, then try again.';
const tooMany = 'You’re in as many groups as one person can be. Leave one, then try again.';
