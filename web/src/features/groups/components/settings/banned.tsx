import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import type { GroupSnapshot } from '@/generated/protocol';
import { useCommand, useNames } from '../../session/groups-context';
import { CommandError } from '../command-error';
import { PeopleList, PersonRow } from './people-list';
import { usePeopleByName } from './use-people-by-name';

export function Banned({ group }: { group: GroupSnapshot }) {
  const byName = usePeopleByName();
  if (group.bans.length === 0) return <EmptyState icon="ban" title="Nobody is banned">Someone you ban can’t come back, even with an invitation.</EmptyState>;
  return <>
    <p className="quiet">Nobody here can come back, even with an invitation, until you unban them.</p>
    <PeopleList of="banned people" people={[...group.bans].sort(byName).map(code => ({ code }))}>
      {({ code }) => <Person groupId={group.id} code={code} />}
    </PeopleList>
  </>;
}

function Person({ groupId, code }: { groupId: string; code: string }) {
  const { nameOf } = useNames();
  const { busy, failure, retry, run } = useCommand();
  return <>
    <PersonRow code={code} end={<Button size="sm" busy={busy} aria-label={'Unban ' + nameOf(code)}
      onClick={() => void run({ type: 'unban', groupId, code })}>Unban</Button>} />
    <CommandError failure={failure} retry={retry} />
  </>;
}
