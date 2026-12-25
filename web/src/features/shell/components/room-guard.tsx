import { useCallback, useState, type ReactNode } from 'react';
import { useBlocker, useNavigate } from 'react-router-dom';
import { ButtonLink } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/dialog';
import { useGroups, useGroupsSession } from '@/features/groups/session/groups-context';
import { callTarget } from '@/features/groups/session/call-state';
import { notSharing } from '@/features/voice/share-publisher-machine';
import { parseInviteLink } from '@/lib/rooms/invite-link';
import { OpenRoom, useOpenRoom } from '@/lib/rooms/open-room';
import { forgetLinkCode } from '@/lib/storage/session-storage';

/** What ends a call, and the button that goes on with it. */
const reasons = {
  join: { doing: 'Joining a room', confirm: 'Leave and join room' },
  open: { doing: 'Opening a room', confirm: 'Leave and open room' },
  invitation: { doing: 'Opening the invitation', confirm: 'Leave call' },
  link: { doing: 'Linking this browser', confirm: 'Leave call' },
} as const;
type Reason = keyof typeof reasons;

/** Pages outside the shell show no call, and a room uses the sound and the
 * screen for itself. */
function reasonOf(pathname: string): Reason | undefined {
  if (pathname.startsWith('/r/')) return 'join';
  if (pathname.startsWith('/present/') || pathname === '/welcome') return 'open';
  return pathname === '/link' ? 'link' : pathname === '/join' ? 'invitation' : undefined;
}

/** Nobody stays in a call without seeing it. Whatever would open a page without
 * the shell during a call waits here for an answer, and staying changes
 * nothing. */
export function RoomGuard({ children }: { children: ReactNode }) {
  const session = useGroupsSession();
  const navigate = useNavigate();
  const [external, setExternal] = useState<string>();
  const blocker = useBlocker(({ nextLocation }) =>
    !!reasonOf(nextLocation.pathname) && !!callTarget(session.getSnapshot().call));
  const asked = blocker.state === 'blocked' && reasonOf(blocker.location.pathname);
  const open = useCallback((url: string) => {
    const invite = parseInviteLink(url);
    if (invite?.sameOrigin) void navigate(invite.appPath);
    else if (callTarget(session.getSnapshot().call)) setExternal(url);
    else window.location.assign(url);
  }, [navigate, session]);
  return (
    <OpenRoom.Provider value={open}>
      {children}
      {asked && <LeaveCall reason={asked} onLeave={() => {
        session.leaveCall();
        blocker.proceed();
      }} onStay={() => {
        // The code was already on its way to the page.
        if (asked === 'link') forgetLinkCode('device');
        blocker.reset();
      }} />}
      {external !== undefined && <LeaveCall reason="join" onStay={() => setExternal(undefined)} onLeave={() => window.location.assign(external)} />}
    </OpenRoom.Provider>
  );
}

/** The question before something that ends the call. */
export function LeaveCall({ reason, onLeave, onStay }: { reason: Reason; onLeave: () => void; onStay: () => void }) {
  const { call, roster } = useGroups();
  const session = useGroupsSession();
  // The call can end by itself while the question is open.
  const [{ name, sharing }] = useState(() => {
    const target = callTarget(call);
    const share = session.media.getSnapshot()?.snapshot.sharing.kind;
    return {
      name: roster.find(group => group.id === target?.groupId)?.channels.find(channel => channel.id === target?.channelId)?.name,
      sharing: !!share && !notSharing(share),
    };
  });
  const { doing, confirm } = reasons[reason];
  return <ConfirmDialog title={name ? 'Leave the call in ' + name + '?' : 'Leave the call?'}
    body={doing + ' ends your call' + (sharing ? ' and stops sharing your screen in it.' : '.')}
    confirm={confirm} cancel="Stay in call" onConfirm={onLeave} onCancel={onStay} />;
}

/** The button that joins a room. It is a link, so it can be copied or opened in
 * another tab. A plain click asks about the call first. */
export function JoinRoom({ url, name, size }: { url: string; name: string; size?: 'sm' }) {
  const open = useOpenRoom();
  return (
    <ButtonLink to={url} size={size} aria-label={'Join ' + name + '’s room'} onClick={event => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      open(url);
    }}>Join</ButtonLink>
  );
}
