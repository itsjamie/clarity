import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { SettingsGroup } from '@/components/ui/settings-group';
import { Skeleton } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { CommandError } from '@/features/groups/components/command-error';
import { ConfirmCommand } from '@/features/groups/components/confirm-command';
import { GroupsNeeded } from '@/features/groups/components/groups-needed';
import { OneField } from '@/features/groups/components/one-field';
import { BlockPerson } from '@/features/groups/components/settings/block-person';
import { PeopleList, PersonRow } from '@/features/groups/components/settings/people-list';
import { usePeopleByName } from '@/features/groups/components/settings/use-people-by-name';
import { useCommand, useGroups } from '@/features/groups/session/groups-context';
import { hasMembership } from '@/features/groups/session/groups-machine';
import { showMe, showMeLabel, showsMe } from '@/features/groups/visibility';
import type { GroupSnapshot } from '@/generated/protocol';
import { normalizeFriendCode } from '@/lib/identity/friend-code';
import { usePrivateList } from '../use-private-list';

export function PrivacySection() {
  const { roster, unavailable } = useGroups();
  const groups = roster.filter(group => !group.direct);
  return <>
    <p className="quiet">Room chat disappears when the room ends. Messages and files in groups and direct messages stay on your server, and whoever runs it can read them.</p>
    {groups.length > 0 && <SettingsGroup title={showMeLabel} description="Members of these groups see it, for this device only. Blocked people never do.">
      {groups.map(group => <Seen key={group.id} group={group} />)}
    </SettingsGroup>}
    {unavailable ? <GroupsNeeded /> : <BlockedPeople />}
  </>;
}

/** One choice for a group, as in its menu. Its own settings split it in two. */
function Seen({ group }: { group: GroupSnapshot }) {
  const { busy, failure, run } = useCommand();
  const seen = showsMe(group);
  return <>
    <Switch label={group.name} checked={seen} busy={busy} onChange={visible => void run(showMe(group.id, visible))}
      description={!seen && group.showPresence && 'They see when you’re online, but not your calls.'} />
    <CommandError failure={failure} />
  </>;
}

function BlockedPeople() {
  const { roster, code: you, nameOf } = useGroups();
  const member = hasMembership(roster);
  const byName = usePeopleByName();
  const { notice, busy, failure, retry } = usePrivateList('listBlocks');
  const [text, setText] = useState('');
  const [mistake, setMistake] = useState<string>();
  const [asked, ask] = useState<{ kind: 'block' | 'unblock'; code: string }>();
  const codes = notice.kind === 'blocks' ? notice.codes : undefined;
  const typed = normalizeFriendCode(text);
  const problem = typed === you ? 'That is your own code.' : typed && codes?.includes(typed) ? 'You already blocked them.' : undefined;
  const close = () => ask(undefined);
  return <>
    <PeopleList of="blocked people" title="Blocked people" people={[...codes ?? []].sort(byName).map(code => ({ code }))}
      none={codes && 'You haven’t blocked anyone.' + (member ? '' : ' To block someone here, join a group or accept a direct message first.')}
      note="Blocking works both ways: no direct messages, status, friend requests or open rooms, and no shared calls. You still see each other in groups you share, and room links still work."
      last={<>
        <GroupsNeeded rows={2} />
        {!codes && busy && <Skeleton rows={2} avatar={28} />}
        <CommandError failure={failure} retry={retry} />
        {codes && member && <OneField bare="plus" label="Friend code to block" action="Block" mono maxLength={48}
          value={text} error={mistake ?? problem} disabled={!!problem} onChange={value => {
            setText(value);
            setMistake(undefined);
          }} onSubmit={() => {
            if (typed) ask({ kind: 'block', code: typed });
            else setMistake('Enter a whole friend code, like clr-ABCD-EFGH.');
          }} />}
      </>}>
      {({ code }) => <PersonRow code={code} end={<Button size="sm" aria-label={'Unblock ' + nameOf(code)} onClick={() => ask({ kind: 'unblock', code })}>Unblock</Button>} />}
    </PeopleList>
    {asked?.kind === 'block' && <BlockPerson code={asked.code} onClose={close} onDone={() => setText('')} />}
    {asked?.kind === 'unblock' && <ConfirmCommand danger={false} title={'Unblock ' + nameOf(asked.code) + '?'} confirm="Unblock" command={{ type: 'unblock', code: asked.code }}
      body="They can message you and see when you’re online again." onClose={close} />}
  </>;
}
