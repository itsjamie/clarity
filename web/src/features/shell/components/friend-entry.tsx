import { useState } from 'react';
import { Avatar } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { Field, TextInput } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { MenuItem, MenuSeparator } from '@/components/ui/menu';
import { NavRow } from '@/components/ui/nav-row';
import { StatusIcon } from '@/components/ui/status-icon';
import { StatusPill } from '@/components/ui/status-pill';
import type { HostedRoom } from '@/generated/protocol';
import { callOf } from '@/features/groups/calls';
import { CommandError } from '@/features/groups/components/command-error';
import { useNames } from '@/features/groups/session/groups-context';
import { useLive } from '@/features/groups/session/live-context';
import { directLabel, useDirect } from '@/features/groups/session/use-direct';
import { useInviteCopy } from '@/hooks/use-invite-copy';
import { contactsStore } from '@/lib/presence/presence-service';
import { formatLastSeen, hereWords, presenceWords, requestWords, roomWords, type FriendRow } from '../lib/friend-rows';
import { JoinRoom } from './room-guard';

/** Whether a room shows something right now. */
export function SharingPill({ room }: { room: HostedRoom }) {
  if (room.sharingState === 'idle') return null;
  return room.sharingState === 'live' ? <StatusPill tone="live">LIVE</StatusPill> : <StatusPill tone="warning">Paused</StatusPill>;
}

/** A friend in a list, with what you can do with them. The sidebar shows the
 * short form. */
export function FriendEntry({ row, short = false }: { row: FriendRow; short?: boolean }) {
  const { code, name, presence, confirmed, pinned, hosting, lastSeenSecondsAgo } = row;
  const { roster = [] } = useLive();
  const { state, open, busy, failure } = useDirect(code);
  const { write } = useInviteCopy();
  const [asking, ask] = useState<'rename' | 'remove'>();
  const close = () => ask(undefined);
  // The words for when they left say it already.
  const left = presence === 'offline' && lastSeenSecondsAgo !== null;
  const pin = pinned && <StatusIcon icon="star-filled" label="Pinned" />;
  const more = {
    menu: <>
      <MenuItem icon="chat" disabled={busy || !open} note={open ? undefined : 'needs a shared group'} onSelect={() => open?.()}>
        {directLabel(state)}
      </MenuItem>
      <MenuItem icon={pinned ? 'star' : 'star-filled'} onSelect={() => contactsStore.pin(code, !pinned)}>{pinned ? 'Unpin' : 'Pin'}</MenuItem>
      <MenuItem icon="pencil" onSelect={() => ask('rename')}>Rename</MenuItem>
      <MenuItem icon="copy" onSelect={() => void write(code)}>Copy friend code</MenuItem>
      <MenuSeparator />
      <MenuItem danger icon="person-remove" onSelect={() => { if (confirmed) ask('remove'); else contactsStore.remove(code); }}>{confirmed ? 'Remove friend' : 'Cancel request'}</MenuItem>
    </>,
  };
  return <>
    {short ? <NavRow {...more} label={name} dimmed={presence !== 'online'} caption={hosting && roomWords(hosting)}
      avatar={<Avatar name={name} size={24} presence={presence} quiet={left} />}
      {...(open ? { onClick: open } : { to: '/friends' })}
      status={hosting ? <JoinRoom url={hosting.viewerUrl} name={name} size="sm" /> : <>
        {pin}
        {!confirmed ? <StatusIcon icon="clock" label={requestWords(row)} />
          : left && <span className="last-seen">
            <span aria-hidden="true">{formatLastSeen(lastSeenSecondsAgo)}</span><span className="sr-only">{presenceWords(row)}</span></span>}
      </>} />
      : <NavRow {...more} label={name} dimmed={presence === 'offline'} caption={doing(row, callOf(roster, code), state === 'outgoing')}
        avatar={<Avatar name={name} presence={presence} quiet />} onClick={open}
        actions={<>
          {pin}
          {hosting ? <><SharingPill room={hosting} /><JoinRoom url={hosting.viewerUrl} name={name} /></>
            : open && <span className="friend-message"><Icon name="chat" /></span>}
        </>} />}
    <CommandError failure={failure} />
    {asking === 'rename' && <RenameFriend row={row} onClose={close} />}
    {asking === 'remove' && <ConfirmDialog danger title={'Remove ' + name + '?'} confirm="Remove friend"
      body="You will no longer see each other’s rooms, or who is online. Groups you share and your direct messages stay."
      onCancel={close} onConfirm={() => contactsStore.remove(code)} />}
  </>;
}

/** What a friend is up to, in words. While nobody can tell, it is their code,
 * unless that is all the name they have. */
function doing(row: FriendRow, call: ReturnType<typeof callOf>, asked: boolean) {
  if (row.hosting) return 'In their room, ' + hereWords(row.hosting);
  if (call) return 'In ' + call.channel.name + ', ' + call.group.name;
  const words = row.presence !== 'none' ? presenceWords(row) : row.name === row.code ? undefined : row.code;
  return asked ? [words, 'message request sent'].filter(Boolean).join(', ') : words;
}

/** Your own name for a friend. Without one they keep the name they share. */
function RenameFriend({ row, onClose }: { row: FriendRow; onClose: () => void }) {
  const { contactName, sharedName } = useNames();
  const [name, setName] = useState(contactName(row.code) ?? '');
  const theirs = sharedName(row.code);
  return (
    <Dialog title={'Rename ' + row.name} onClose={onClose} footer={<>
      <Button size="lg" onClick={onClose}>Cancel</Button>
      <Button size="lg" variant="primary" onClick={() => {
        contactsStore.rename(row.code, name);
        onClose();
      }}>Save name</Button>
    </>}>
      <Field label="Nickname" hint={theirs ? 'Only you see it. Leave it empty to call them ' + theirs + '.' : 'Only you see it. Their friend code is ' + row.code + '.'}>
        {control => <TextInput {...control} size="lg" value={name} placeholder={theirs} autoComplete="off" onChange={event => setName(event.target.value)} />}
      </Field>
    </Dialog>
  );
}
