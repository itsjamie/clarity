import { Fragment, useState } from 'react';
import { Avatar, IconTile } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { NavRow } from '@/components/ui/nav-row';
import type { GroupSnapshot } from '@/generated/protocol';
import { CommandError } from '@/features/groups/components/command-error';
import { sharedGroup } from '@/features/groups/session/directs';
import { useCommand, useGroups, useNames } from '@/features/groups/session/groups-context';
import { useSessionState } from '@/hooks/use-session-state';
import { contactsStore, dismissedRequestsStore, identityStore } from '@/lib/presence/presence-service';
import { Block, Known } from './block';

/** Everyone who wants something from you: to write, or to be friends. Keep it
 * on the page without any of them too, because the last answer empties it. */
export function WaitingForYou({ messages, friends }: { messages: GroupSnapshot[]; friends: string[] }) {
  const { go } = useGroups();
  const introduce = useIntroduction();
  const accept = useCommand();
  const decline = useCommand();
  const [answered, answer] = useState<string>();
  const busy = accept.busy || decline.busy;
  if (messages.length + friends.length === 0) return null;
  return <Block title="Waiting for you">
    {messages.map(({ id, direct }) => {
      const { name, ...about } = introduce(direct!.peer, 'wants to message you');
      const open = () => go({ kind: 'direct', groupId: id });
      const mine = answered === id;
      return <Fragment key={id}>
        <NavRow {...about} onClick={open} actions={
          <span className="answers">
            <Button aria-label={'Decline messages from ' + name} busy={mine && decline.busy} disabled={busy && !(mine && decline.busy)} onClick={() => {
              answer(id);
              accept.clear();
              void decline.run({ type: 'dismissDirect', id });
            }}>Decline</Button>
            <Button variant="primary" aria-label={'Accept messages from ' + name} busy={mine && accept.busy} disabled={busy && !(mine && accept.busy)} onClick={() => {
              answer(id);
              decline.clear();
              void accept.run({ type: 'acceptDirect', id }).then(done => { if (done) open(); });
            }}>Accept</Button>
          </span>} />
        {mine && <CommandError failure={accept.failure ?? decline.failure} />}
      </Fragment>;
    })}
    <FriendRequests codes={friends} />
  </Block>;
}

/** Rows for people who added you as a friend and wait for the same from you. */
export function FriendRequests({ codes }: { codes: string[] }) {
  const { friendCode } = useSessionState(identityStore);
  const { sharedName } = useNames();
  const introduce = useIntroduction();
  const accept = (code: string) => {
    try {
      contactsStore.add(code, '', friendCode);
      // Whoever asked already said who they are.
      contactsStore.learnName(code, sharedName(code) ?? '');
    } catch {
      // Already a contact or a malformed code. Accept could never work, so the
      // request goes instead.
      dismissedRequestsStore.dismiss(code);
    }
  };
  return codes.map(code => {
    const { name, ...about } = introduce(code, 'wants to be friends');
    return <NavRow key={code} {...about} actions={
      <span className="answers">
        <Button aria-label={'Ignore ' + name} onClick={() => dismissedRequestsStore.dismiss(code)}>Ignore</Button>
        <Button variant="primary" aria-label={'Accept ' + name} onClick={() => accept(code)}>Accept</Button>
      </span>} />;
  });
}

/** What there is to know about someone who asks: the name they share and where
 * from, and always the code. */
function useIntroduction() {
  const { roster, nameOf } = useGroups();
  return (code: string, wish: string) => {
    const name = nameOf(code);
    const nameless = name === code;
    const shared = sharedGroup(roster, code);
    return {
      name, label: (nameless ? 'Somebody' : name) + ' ' + wish, caption: <Known by={shared ? 'From ' + shared.name : 'Friend code'} code={code} />,
      avatar: nameless ? <IconTile icon="person" /> : <Avatar name={name} />,
    };
  };
}
