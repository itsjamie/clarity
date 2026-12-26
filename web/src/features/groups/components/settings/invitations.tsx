import { useState } from 'react';
import { Button } from '@/components/ui/button';
import { NavRow } from '@/components/ui/nav-row';
import { StatusPill } from '@/components/ui/status-pill';
import type { GroupInvite, GroupSnapshot } from '@/generated/protocol';
import { useNow } from '@/hooks/use-now';
import { useGroups } from '../../session/groups-context';
import { ConfirmCommand } from '../confirm-command';
import { InvitePeople, oneEach } from './invite-people';
import { moment, sentence } from './moment';
import { RowList } from './row-list';

/** A new invitation, and the ones that nobody has used yet. */
export function Invitations({ group }: { group: GroupSnapshot }) {
  const { notice } = useGroups();
  const now = useNow(30_000);
  const open = group.invites.filter(invite => invite.expiresAt * 1000 > now).sort((a, b) => a.expiresAt - b.expiresAt);
  return <>
    <p className="quiet">{oneEach}</p>
    <InvitePeople group={group} />
    <RowList title="Open invitations">
      {open.length > 0 ? open.map(invite => <Invitation key={invite.id} group={group} invite={invite} fresh={notice.kind === 'invite' && notice.inviteId === invite.id} />)
        : <p className="quiet row-list__none">No open invitations.</p>}
    </RowList>
  </>;
}

function Invitation({ group, invite, fresh }: { group: GroupSnapshot; invite: GroupInvite; fresh: boolean }) {
  const [asked, ask] = useState(false);
  const until = moment(invite.expiresAt);
  return (
    <div className="row-card__item">
      <NavRow icon="link" label={'Works until ' + until} status={<>
        {fresh && <StatusPill tone="accent">New</StatusPill>}
        <Button size="sm" aria-label={'Revoke the invitation that works until ' + until} onClick={() => ask(true)}>Revoke</Button>
      </>} />
      {asked && <ConfirmCommand title="Revoke this invitation?" confirm="Revoke invitation"
        command={{ type: 'revokeInvite', groupId: group.id, inviteId: invite.id }} onClose={() => ask(false)}
        body={sentence('It works until ' + until) + ' Once revoked, its link lets nobody in.'} />}
    </div>
  );
}
