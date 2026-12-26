import { useEffect } from 'react';

import { announceHosting, ensurePresenceStarted } from '@/lib/presence/presence-service';

import { impliedSharingState } from './capture-machine';
import type { PresenterSessionState } from './presenter-session';

interface HostedRoom {
  roomId: string;
  viewerUrl: string;
  presenterSecret: string;
}

/**
 * Tells friends about the room while it is open here. They see what this device is doing, not what
 * the server last heard.
 */
export function useHosting({ roomId, viewerUrl, presenterSecret }: HostedRoom, state: PresenterSessionState) {
  const { capture, connection, snapshot } = state;
  const open = snapshot !== null && capture.kind !== 'ended' && connection.kind !== 'rejected';
  const viewerCount = snapshot?.approvedViewers.length ?? 0;
  const sharingState = impliedSharingState(capture);
  useEffect(() => {
    ensurePresenceStarted();
    announceHosting(open ? { room: { roomId, viewerUrl, viewerCount, sharingState }, presenterSecret } : null);
  }, [open, presenterSecret, roomId, sharingState, viewerCount, viewerUrl]);
  useEffect(() => () => announceHosting(null), []);
}
