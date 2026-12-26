import { useState } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { Field, Select } from '@/components/ui/field';
import type { GroupSnapshot } from '@/generated/protocol';
import { useCommand, useGroups } from '../../session/groups-context';
import { usePeopleByName } from './use-people-by-name';

export const giveGroupBody = 'They become the owner and you become a member. Invitations you made stop working. Only they can undo it.';

/** Chooses who gets the group, in the same step as the question. */
export function GiveGroup({ group, onClose }: { group: GroupSnapshot; onClose: () => void }) {
  const { code: you, nameOf } = useGroups();
  const byName = usePeopleByName();
  const { busy, failure, run } = useCommand();
  const [to, choose] = useState('');
  const others = group.members.map(({ code }) => code).filter(code => code !== you).sort(byName);
  const chosen = others.includes(to) ? to : '';
  return (
    <Dialog title={'Give ' + group.name + ' to someone else?'} subtitle={giveGroupBody} onClose={() => { if (!busy) onClose(); }} footer={<>
      <Button size="lg" disabled={busy} onClick={onClose}>Cancel</Button>
      <Button size="lg" variant="danger-solid" busy={busy} disabled={!chosen}
        onClick={() => void run({ type: 'transfer', groupId: group.id, code: chosen }).then(done => { if (done) onClose(); })}>Give ownership</Button>
    </>}>
      {failure && <Banner tone="error">{failure}</Banner>}
      <Field label="New owner">
        {control => <Select {...control} value={chosen} onChange={event => choose(event.target.value)}>
          <option value="" disabled>Choose a member</option>
          {/* Two people can have the same name. */}
          {others.map(code => <option key={code} value={code}>{nameOf(code) === code ? code : nameOf(code) + ', ' + code}</option>)}
        </Select>}
      </Field>
    </Dialog>
  );
}
