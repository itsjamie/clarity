import { useEffect, useState } from 'react';
import { Button } from '@/components/ui/button';
import { CopyCode } from '@/components/ui/copy-code';
import { Dialog } from '@/components/ui/dialog';
import { Segmented } from '@/components/ui/segmented';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import type { GroupSnapshot } from '@/generated/protocol';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { writeAppLink } from '@/lib/rooms/app-link';
import { useCommand, useGroups, useGroupsSession } from '../../session/groups-context';
import { CommandError } from '../command-error';
import { moment, sentence } from './moment';

const lifetimes = [{ value: '3600', label: '1 hour' }, { value: '86400', label: '1 day' }, { value: '604800', label: '7 days' }] as const;

/** What follows from an invitation being for one person. */
export const oneEach = 'Send each friend a link of their own.';

/** Makes an invitation for one person, copies its link, and shows it until this
 * closes. */
export function InvitePeople({ group }: { group: GroupSnapshot }) {
  const session = useGroupsSession();
  const { notice } = useGroups();
  const { busy, failure, retry, run } = useCommand();
  const { copy, write } = useInviteCopy();
  const [lifetime, setLifetime] = useState<typeof lifetimes[number]['value']>('86400');
  const invite = notice.kind === 'invite' && notice.groupId === group.id ? notice : undefined;
  const until = group.invites.find(({ id }) => id === invite?.inviteId)?.expiresAt;
  useEffect(() => () => session.dismissNotice(), [session]);
  async function create() {
    if (!await run({ type: 'createInvite', groupId: group.id, ttlSeconds: Number(lifetime) })) return;
    const made = session.getSnapshot().notice;
    if (made.kind === 'invite') void write(linkOf(made.token));
  }
  return (
    <form className="invite" onSubmit={event => {
      event.preventDefault();
      if (!busy) void create();
    }}>
      <SettingsGroup>
        <SettingsRow title="Works for">
          <Segmented label="Works for" value={lifetime} options={lifetimes} onChange={setLifetime} />
          <Button type="submit" variant={invite ? 'neutral' : 'primary'} busy={busy}>{invite ? 'Create another' : 'Create and copy'}</Button>
        </SettingsRow>
      </SettingsGroup>
      <CommandError failure={failure} retry={retry} />
      {invite && <CopyCode label="Invitation link" copy="Copy link" value={linkOf(invite.token)} variant="primary" />}
      <p className="quiet" role="status">{invite && (copy.kind === 'copied' ? 'Copied. ' : '')
        + sentence('Works once, for one person' + (until ? ', until ' + moment(until) : '')) + ' Whoever opens it sees the name of the group.'}</p>
    </form>
  );
}

const linkOf = (code: string) => writeAppLink({ kind: 'group', origin: window.location.origin, code });

export function InviteDialog({ group, onClose }: { group: GroupSnapshot; onClose: () => void }) {
  return <Dialog title="Invite people" subtitle={oneEach} onClose={onClose}><InvitePeople group={group} /></Dialog>;
}
