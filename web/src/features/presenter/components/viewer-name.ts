import type { PeerSnapshot, RoomSnapshot } from '@/generated/protocol';
import { GUEST_NAME } from '@/lib/chat/chat-log';
import { contactName } from '@/lib/identity/contacts-store';
import { contactsStore } from '@/lib/presence/presence-service';

/** Your name for a friend, else the name they gave, else "Guest". */
export function viewerName({ displayName, friendCode }: Pick<PeerSnapshot, 'displayName' | 'friendCode'>): string {
  const yours = friendCode && contactName(contactsStore.getSnapshot().contacts, friendCode);
  return yours || displayName?.trim() || GUEST_NAME;
}

/** Someone in the room or waiting at the door, by id. */
export function viewerNameIn(snapshot: RoomSnapshot | null, peerId: string): string {
  const viewer = [...(snapshot?.pendingViewers ?? []), ...(snapshot?.approvedViewers ?? [])]
    .find((candidate) => candidate.peerId === peerId);
  return viewer ? viewerName(viewer) : GUEST_NAME;
}
