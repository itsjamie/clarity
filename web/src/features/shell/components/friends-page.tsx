import { Page } from '@/components/layout/page';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { NavRow } from '@/components/ui/nav-row';
import { useNames } from '@/features/groups/session/groups-context';
import { useHeldRow } from '@/hooks/use-held-row';
import { useNow } from '@/hooks/use-now';
import { useSessionState } from '@/hooks/use-session-state';
import { INVITE_TTL_MS, type Contact } from '@/lib/identity/contacts-store';
import { contactsStore } from '@/lib/presence/presence-service';
import { requestWords, type FriendRow } from '../lib/friend-rows';
import { useFriendRequests } from '../lib/use-friend-requests';
import { useFriends } from '../lib/use-friends';
import { AddFriend } from './add-friend';
import { Block, Known } from './block';
import { FriendEntry } from './friend-entry';
import { FriendRequests } from './requests';

/** Requests, then your friends. Until there is one, how to add the first. */
export function FriendsPage({ onAddFriend }: { onAddFriend: () => void }) {
  const { contacts } = useSessionState(contactsStore);
  const { rows, connected } = useFriends();
  const requests = useFriendRequests();
  const friends = rows.filter(row => row.confirmed);
  const sent = contacts.filter(contact => !contact.confirmed);
  return (
    <Page title="Friends" icon="people" actions={friends.length > 0 && <Button icon="person-add" onClick={onAddFriend}>Add a friend</Button>}>
      {requests.length + sent.length > 0 && <Block title="Friend requests">
        <FriendRequests codes={requests} />
        {sent.map(contact => <SentRequest key={contact.code} contact={contact} />)}
      </Block>}
      {friends.length > 0 ? <YourFriends friends={friends} connected={connected} />
        : <section className="home-block" aria-labelledby="add-friend">
          <h2 id="add-friend">Add a friend</h2>
          <p className="quiet">Add each other to see who is online and join each other’s rooms.</p>
          <div className="card"><AddFriend /></div>
        </section>}
    </Page>
  );
}

/** Who can be reached now, then the rest. While nobody's presence is known,
 * they are all one list: the one of the row that was last in use, which may
 * still be asking something. */
function YourFriends({ friends, connected }: { friends: FriendRow[]; connected: boolean }) {
  const { held, hold } = useHeldRow<{ code?: string; online: boolean }>({ online: true });
  const list = (online: boolean) => {
    const rows = friends.filter(row => (!connected || row.code === held.code ? held.online : row.presence === 'online') === online);
    const title = !connected ? 'All friends' : online ? 'Online' : 'Offline';
    return rows.length > 0 && <Block title={title + ', ' + rows.length} label={title}>
      {rows.map(row => <div key={row.code} className="row-card__item" {...hold({ code: row.code, online })}><FriendEntry row={row} /></div>)}
    </Block>;
  };
  return <div className="friends" role="region" aria-label="Your friends">{list(true)}{list(false)}</div>;
}

function SentRequest({ contact }: { contact: Contact }) {
  const { code, addedAt } = contact;
  const { nameOf } = useNames();
  const now = useNow(30_000);
  const name = nameOf(code);
  return <NavRow avatar={<Avatar name={name} />} label={name} caption={<Known by={requestWords(contact) + ', ' + expires(addedAt + INVITE_TTL_MS - now)} code={name === code ? undefined : code} />}
    actions={<Button aria-label={'Cancel the request to ' + name} onClick={() => contactsStore.remove(code)}>Cancel</Button>} />;
}

/** How long a request is still good for, so nobody wonders where it went. */
function expires(remaining: number): string {
  if (remaining <= 60_000) return 'expires any moment';
  const minutes = Math.round(remaining / 60_000);
  return 'expires in ' + minutes + (minutes === 1 ? ' minute' : ' minutes');
}
