import { webcrypto } from 'node:crypto';
import type { GroupSnapshot } from '@/generated/protocol';
import { identityStore } from '@/lib/presence/presence-service';
import { keepLinkCode } from '@/lib/storage/session-storage';
import { direct, group, identity, invitation, mara, member, playProfile, stubInvitation, you } from '@/testing/groups-server';
import type { Outcome } from './command-outcome';
import { InvitationControl } from './invitation-control';
import { recallInvitation, rememberInvitation } from './used-invitations';

type Session = ConstructorParameters<typeof InvitationControl>[0];
type View = ReturnType<Session['getSnapshot']>;

const crew = group({ members: [member(you), member(mara, { role: 'owner' })] });
const other = group({ id: 'o', name: 'Book club' });
const offer = { id: crew.id, group: 'Weekend crew', members: 5, full: false, from: 'Mara' };
/** From a server that tells nothing about an invitation. */
const nothing = () => vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response('', { status: 404 }))));
const online = { kind: 'online' } as const;
const connecting = (attempt: number) => ({ kind: 'connecting', attempt, denied: false }) as const;

/** A session that the test leads. */
function play(first: Partial<View> = {}) {
  let view = { account: { kind: 'own' }, connection: online, roster: [], ...first } as unknown as View;
  const listeners = new Set<() => void>();
  let end!: (outcome: Outcome) => void;
  const session = {
    getSnapshot: () => view,
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    retry: vi.fn(), report: vi.fn(), appear: vi.fn(),
    send: vi.fn<Session['send']>(() => new Promise(resolve => { end = resolve; })),
  };
  const change = (more: Partial<View>) => {
    view = { ...view, ...more };
    listeners.forEach(listener => listener());
  };
  return {
    session, change, waiting: () => listeners.size,
    /** Answers the attempt to join, with the groups that there are by then. */
    async answer(outcome: Outcome, ...roster: GroupSnapshot[]) {
      await vi.waitFor(() => expect(session.send).toHaveBeenCalled());
      change({ roster });
      end(outcome);
    },
  };
}

/** An invitation on screen that leads somewhere. */
async function open(session: Session, preview: Parameters<typeof stubInvitation>[0] | typeof nothing = offer) {
  if (typeof preview === 'function') preview();
  else stubInvitation(preview);
  const control = new InvitationControl(session, invitation);
  const leave = control.subscribe(() => undefined);
  control.look();
  await vi.waitFor(() => expect(control.getSnapshot().kind).toBe('offered'));
  return { control, leave };
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  vi.stubGlobal('crypto', webcrypto);
  vi.spyOn(identityStore, 'load').mockResolvedValue();
  vi.spyOn(identityStore, 'getSnapshot').mockReturnValue(identity);
  vi.spyOn(identityStore, 'create').mockResolvedValue();
  vi.spyOn(identityStore, 'setDisplayName').mockReturnValue();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('Looking where an invitation leads', () => {
  it('needs neither a profile nor a connection', async () => {
    const { session } = play({ connection: connecting(3) });
    const { control } = await open(session);
    expect(control.getSnapshot()).toEqual({ kind: 'offered', offer });
    expect(identityStore.create).not.toHaveBeenCalled();
    expect(session.retry).not.toHaveBeenCalled();
  });

  it('believes only the answer to the last question', async () => {
    const answers: ((response: Response) => void)[] = [];
    const asked = vi.fn<typeof fetch>(() => new Promise(resolve => answers.push(resolve)));
    vi.stubGlobal('fetch', asked);
    const control = new InvitationControl(play().session, invitation);
    const stop = control.look();
    stop();
    expect(asked.mock.calls[0]![1]!.signal!.aborted).toBe(true);
    control.look();
    answers[0]!(Response.json({ id: 'offered', group: 'An old answer', members: 1, full: false }));
    await new Promise(resolve => setTimeout(resolve));
    expect(control.getSnapshot().kind).toBe('looking');
    answers[1]!(Response.json(offer));
    await vi.waitFor(() => expect(control.getSnapshot()).toEqual({ kind: 'offered', offer }));
  });

  it('remembers the group that a used one led into, as long as that is still there', async () => {
    const found = async (session: Session) => {
      stubInvitation();
      const control = new InvitationControl(session, invitation);
      control.look();
      await vi.waitFor(() => expect(control.getSnapshot().kind).not.toBe('looking'));
      return control.getSnapshot();
    };
    await expect(found(play({ roster: [crew] }).session)).resolves.toEqual({ kind: 'gone' });
    await rememberInvitation(invitation, crew.id);
    await expect(found(play({ roster: [other, crew] }).session)).resolves.toEqual({ kind: 'member', groupId: crew.id });
    await expect(found(play({ roster: [other] }).session)).resolves.toEqual({ kind: 'gone' });
    // Without its groups nobody can tell, and the code works no more either way.
    await expect(found(play({ connection: { kind: 'failed', error: 'connection' } }).session)).resolves.toEqual({ kind: 'gone' });
    await expect(found(play({ account: { kind: 'none' }, connection: connecting(0) }).session)).resolves.toEqual({ kind: 'gone' });
  });
});

describe('Joining with an invitation', () => {
  it('makes the profile, waits for the connection, and names the group that is new', async () => {
    keepLinkCode({ kind: 'group', code: invitation });
    const { create } = playProfile();
    const { session, change, answer } = play({ account: { kind: 'none' }, connection: { kind: 'closed' } });
    create.mockImplementation(() => {
      change({ account: { kind: 'own' } as never, connection: connecting(0) });
      return Promise.resolve();
    });
    const { control } = await open(session);
    const joined = control.join(true, 'Nora');
    expect(control.getSnapshot()).toMatchObject({ kind: 'joining', offer });
    await vi.waitFor(() => expect(session.retry).toHaveBeenCalled());
    expect(create).toHaveBeenCalledExactlyOnceWith('Nora');
    expect(session.send).not.toHaveBeenCalled();
    // Someone else may write to them at the same moment.
    change({ connection: online, roster: [other] });
    await answer({ kind: 'done' }, other, direct(mara, 'incoming'), crew);
    await expect(joined).resolves.toEqual({ kind: 'joined', groupId: crew.id });
    expect(session.send).toHaveBeenCalledExactlyOnceWith({ type: 'redeem', token: invitation, seen: true });
    expect(control.getSnapshot()).toEqual({ kind: 'joined', offer, groupId: crew.id });
    expect(sessionStorage).toHaveLength(0);
    await vi.waitFor(() => expect(recallInvitation(invitation)).resolves.toBe(crew.id));
    expect(session.report).not.toHaveBeenCalled();
  });

  it('asks once for a double click', async () => {
    const { session, answer } = play();
    const { control } = await open(session);
    const first = control.join(false);
    await expect(control.join(false)).resolves.toBeUndefined();
    await answer({ kind: 'done' }, crew);
    await expect(first).resolves.toMatchObject({ kind: 'joined' });
    await expect(control.join(false)).resolves.toBeUndefined();
    expect(session.send).toHaveBeenCalledExactlyOnceWith({ type: 'redeem', token: invitation, seen: false });
    expect(identityStore.create).not.toHaveBeenCalled();
    expect(identityStore.setDisplayName).not.toHaveBeenCalled();
  });

  it('gives a profile without a name the one that was typed', async () => {
    const { session, answer } = play();
    const { control } = await open(session);
    const joined = control.join(true, 'Nora');
    expect(identityStore.setDisplayName).toHaveBeenCalledExactlyOnceWith('Nora');
    await answer({ kind: 'done' }, crew);
    await joined;
  });

  it('says so when this browser keeps no profile', async () => {
    playProfile().create.mockRejectedValue(new Error('QuotaExceededError'));
    const { session } = play();
    const { control } = await open(session);
    await control.join(true, 'Nora');
    expect(control.getSnapshot()).toEqual({ kind: 'offered', offer, problem: 'This browser couldn’t save your profile. Leave private browsing, or use another browser.' });
    expect(session.send).not.toHaveBeenCalled();
    control.edited();
    expect(control.getSnapshot()).toEqual({ kind: 'offered', offer });
  });

  it('gives up after one attempt to connect, and can be tried again', async () => {
    const { session, change, answer, waiting } = play({ connection: connecting(2) });
    const { control } = await open(session);
    const first = control.join(true);
    await vi.waitFor(() => expect(waiting()).toBe(1));
    change({ connection: connecting(3) });
    await first;
    expect(control.getSnapshot()).toMatchObject({ kind: 'offered', problem: 'The server couldn’t be reached. Try again once you’re connected.' });
    expect(waiting()).toBe(0);
    const second = control.join(true);
    change({ connection: online });
    await answer({ kind: 'done' }, crew);
    await expect(second).resolves.toEqual({ kind: 'joined', groupId: crew.id });
  });

  it('explains a server that has no groups', async () => {
    const { session, change } = play({ connection: connecting(0) });
    const { control } = await open(session, { id: 'offered', group: 'Weekend crew', members: 5, full: false });
    const joined = control.join(true);
    change({ connection: { kind: 'failed', error: 'disabled' } });
    await joined;
    expect(control.getSnapshot()).toMatchObject({ problem: expect.stringMatching(/aren’t turned on for this server/) as string });
  });

  // Two groups can have the same name.
  const twin = { ...crew, id: 'twin' };

  it('knows which group someone is in already', async () => {
    const ask = async (preview: Parameters<typeof open>[1]) => {
      const { session, answer } = play({ roster: [other, crew, twin] });
      const { control, leave } = await open(session, preview);
      const joined = control.join(true);
      await answer({ kind: 'refused', error: 'conflict' }, other, crew, twin);
      await joined;
      leave();
      return control.getSnapshot();
    };
    await expect(ask(offer)).resolves.toEqual({ kind: 'member', offer, groupId: crew.id });
    await expect(ask({ ...offer, id: twin.id })).resolves.toMatchObject({ kind: 'member', groupId: twin.id });
    await expect(ask(nothing)).resolves.toEqual({ kind: 'member', offer: {} });
  });

  it('knows a code that this person used up, in another tab or when an answer got lost', async () => {
    const ask = async (preview: Parameters<typeof open>[1], ...roster: GroupSnapshot[]) => {
      const { session, answer } = play({ roster });
      const { control } = await open(session, preview);
      const joined = control.join(true);
      await answer({ kind: 'refused', error: 'invalidInvite' }, ...roster);
      await expect(joined).resolves.toBeUndefined();
      return control.getSnapshot();
    };
    await expect(ask(offer, other, twin)).resolves.toEqual({ kind: 'gone' });
    await expect(ask(nothing, crew)).resolves.toEqual({ kind: 'gone' });
    // Nothing is remembered, but they are in the group that the code was for.
    await expect(ask(offer, other, twin, crew)).resolves.toEqual({ kind: 'member', offer, groupId: crew.id });
    await vi.waitFor(() => expect(recallInvitation(invitation)).resolves.toBe(crew.id));
    await expect(ask(nothing, other, twin, crew)).resolves.toEqual({ kind: 'member', offer: {}, groupId: crew.id });
  });

  it.each([
    ['invalidInvite', undefined, { kind: 'gone' }],
    ['forbidden', undefined, { kind: 'refused', offer }],
    ['limitReached', { ...offer, full: true }, { kind: 'offered', problem: 'This group is full. Ask Mara to make room, then try again.' }],
    ['limitReached', { id: crew.id, group: 'Weekend crew', members: 32, full: true }, { kind: 'offered', problem: 'This group is full. Ask whoever invited you to make room, then try again.' }],
    ['limitReached', undefined, { kind: 'offered', problem: 'You’re in as many groups as one person can be. Leave one, then try again.' }],
    ['limitReached', nothing, { kind: 'offered', problem: 'This group is full, or you’re in too many groups.' }],
    ['rateLimited', undefined, { kind: 'offered', problem: 'Too many requests. Wait a moment before trying again.' }],
  ] as const)('ends as the server says: %s for %o', async (error, preview, state) => {
    const { session, answer } = play();
    const { control } = await open(session, preview);
    const joined = control.join(true);
    await answer({ kind: 'refused', error });
    await expect(joined).resolves.toBeUndefined();
    expect(control.getSnapshot()).toMatchObject(state);
    expect(session.report).not.toHaveBeenCalled();
  });

  it('notices a group that filled up while the invitation was on screen', async () => {
    const { session, answer } = play();
    const { control } = await open(session);
    stubInvitation({ ...offer, members: 32, full: true });
    const joined = control.join(true);
    await answer({ kind: 'refused', error: 'limitReached' });
    await joined;
    expect(control.getSnapshot()).toEqual({ kind: 'offered', offer, problem: 'This group is full. Ask Mara to make room, then try again.' });
  });

  describe('when the answer gets lost', () => {
    const lose = async (seen: boolean) => {
      const played = play({ roster: [other] });
      const { control } = await open(played.session);
      const joined = control.join(seen);
      await vi.waitFor(() => expect(played.session.send).toHaveBeenCalled());
      played.change({ connection: { kind: 'reconnecting', attempt: 0, last: { groups: [other] } } });
      await played.answer({ kind: 'unconfirmed' }, other);
      await vi.waitFor(() => expect(played.session.retry).toHaveBeenCalledTimes(2));
      return { ...played, control, joined };
    };

    it('finds out from the next groups that it worked', async () => {
      const { session, change, joined } = await lose(true);
      change({ connection: online, roster: [other, crew] });
      await expect(joined).resolves.toEqual({ kind: 'joined', groupId: crew.id });
      expect(session.appear).toHaveBeenCalledExactlyOnceWith(crew.id);
    });

    it('stays hidden for someone who wants that', async () => {
      const { session, change, joined } = await lose(false);
      change({ connection: online, roster: [other, crew] });
      await joined;
      expect(session.appear).not.toHaveBeenCalled();
    });

    it('can be tried again when it did not, or when nobody knows', async () => {
      const still: Partial<View> = { connection: { kind: 'reconnecting', attempt: 1, last: { groups: [other] } } };
      for (const next of [{ connection: online, roster: [other] }, still]) {
        const { change, control, joined } = await lose(true);
        change(next);
        await expect(joined).resolves.toBeUndefined();
        expect(control.getSnapshot()).toMatchObject({ kind: 'offered', problem: 'The connection was lost before you were in. Try again.' });
      }
    });
  });

  it('tells the app what went wrong when it is no longer on screen', async () => {
    for (const error of ['invalidInvite', 'forbidden', 'conflict', 'limitReached', 'unavailable'] as const) {
      const { session, answer } = play();
      const { control, leave } = await open(session);
      const joined = control.join(true);
      leave();
      await answer({ kind: 'refused', error });
      await expect(joined).resolves.toBeUndefined();
      expect(session.report).toHaveBeenCalledExactlyOnceWith({ type: 'redeem', token: invitation, seen: true }, { kind: 'refused', error });
    }
  });

  it('opens nothing for someone who went elsewhere while it worked', async () => {
    const { session, answer } = play();
    const { control, leave } = await open(session);
    const joined = control.join(true);
    leave();
    await answer({ kind: 'done' }, crew);
    await expect(joined).resolves.toBeUndefined();
    expect(session.report).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(recallInvitation(invitation)).resolves.toBe(crew.id));
  });
});
