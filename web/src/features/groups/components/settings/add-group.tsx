import { useLayoutEffect, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { Page } from '@/components/layout/page';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { Switch } from '@/components/ui/switch';
import { usePhone } from '@/hooks/use-media';
import { useOpenRoom } from '@/lib/rooms/open-room';
import { readPastedLink, type PastedLink } from '@/lib/rooms/pasted-link';
import { keepLinkCode } from '@/lib/storage/session-storage';
import { useCommand, useGroups, useGroupsSession } from '../../session/groups-context';
import { useOpenGroup } from '../../session/use-invitation';
import { showMeHint, showMeLabel } from '../../visibility';
import { GroupsNeeded } from '../groups-needed';
import { OneField } from '../one-field';

/** Two ways into a group: an invitation from someone, or a group of your own. */
export function AddGroup({ onBack }: { onBack?: () => void }) {
  const { account, known, canCreate } = useGroups();
  return (
    <Page title="Add a group" icon="plus" onBack={onBack}>
      <p className="quiet">A group is where you and your friends chat, call and share screens.</p>
      <GroupsNeeded />
      {known && <>
        <div className="add-group"><Join /><Create /></div>
        {!canCreate && <SettingsGroup>
          <SettingsRow title="Want a new group?" description={account.kind === 'own'
            ? <>Whoever runs this server decides who can create one. If that’s you, see <Link to="/settings/server">Server and network</Link>.</>
            : 'Only the first device of an account can create one.'} />
        </SettingsGroup>}
      </>}
    </Page>
  );
}

/** Takes what a friend sent. An invitation shows its group first, and nothing
 * is sent before that. */
function Join() {
  const { go } = useGroups();
  const navigate = useNavigate();
  const openRoom = useOpenRoom();
  const [text, setText] = useState('');
  const [refused, refuse] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const phone = usePhone();
  const link = readPastedLink(text);
  // Most people come with something to paste. On a phone the keyboard would cover the page.
  useLayoutEffect(() => { if (!phone) field.current?.focus(); }, [phone]);
  const open = () => {
    if (!link || link.kind === 'broken') return refuse(true);
    if (link.kind === 'room') return openRoom(link.url);
    if (link.host) return void window.open(link.url, '_blank', 'noopener');
    if (link.kind === 'group') return go({ kind: 'invitation', code: link.code });
    keepLinkCode(link);
    void navigate('/link');
  };
  return (
    <section className="card" aria-labelledby="join-title">
      <h2 id="join-title">Join a group</h2>
      <p className="quiet">Its owner or a moderator can invite you.</p>
      <OneField label="Invitation link or code" placeholder="Paste it here" action="Continue" variant="primary" mono maxLength={2048} inputRef={field}
        value={text} error={refused && 'That isn’t a whole invitation. Copy all of it, and paste it here.'} hint={leadsTo(link)}
        onChange={value => {
          setText(value);
          refuse(false);
        }} onSubmit={open} />
    </section>
  );
}

/** Where the button goes from here, before anybody presses it. */
function leadsTo(link?: PastedLink) {
  if (!link || link.kind === 'broken') return 'You see the group before you join it.';
  const { host } = link;
  switch (link.kind) {
    case 'group': return host ? 'This invitation is for ' + host + '. It opens in a new tab.' : 'You see the group before you join it.';
    case 'room': return 'This is a link to a room' + (host ? ' on ' + host + '.' : '.');
    case 'device': return 'This link brings in the groups of another device' + (host ? ' on ' + host + '. It opens in a new tab.' : '.');
  }
}

/** Only for whoever the server lets create groups. It stays and shows nothing
 * for anyone else, because the answer that brings a new group may also say that
 * it was the last one. Whether its members may see you is asked here, because
 * nobody would look for it later, and a group where everybody seems to be away
 * is of no use. */
function Create() {
  const session = useGroupsSession();
  const { canCreate } = useGroups();
  const openGroup = useOpenGroup();
  const { busy, failure, run, clear } = useCommand();
  const [name, setName] = useState('');
  const [seen, see] = useState(true);
  const create = async (named: string) => {
    const before = new Set(session.getSnapshot().roster.map(group => group.id));
    if (!await run({ type: 'create', name: named, seen })) return;
    const group = session.getSnapshot().roster.find(item => !before.has(item.id) && !item.direct);
    if (group) openGroup(group.id);
  };
  if (!canCreate) return null;
  return (
    <section className="card" aria-labelledby="create-title">
      <h2 id="create-title">Create a group</h2>
      <p className="quiet">You own it and decide who joins.</p>
      <OneField label="Group name" placeholder="Weekend crew" action="Create" maxLength={48} value={name} busy={busy} error={failure}
        hint="You can change it later."
        onChange={value => {
          setName(value);
          clear();
        }} onSubmit={value => void create(value)} />
      <Switch label={showMeLabel} description={showMeHint} checked={seen} onChange={see} />
    </section>
  );
}
