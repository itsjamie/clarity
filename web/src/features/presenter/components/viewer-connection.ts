import { isRecovering } from '../webrtc/peer-recovery-machine';
import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';

export interface ViewerConnection {
  /** Said after the viewer's name. */
  words: 'Good connection' | 'Weak connection' | 'Connecting…' | 'Reconnecting…' | 'Connection lost';
  tone: 'good' | 'weak' | 'waiting' | 'lost';
}

/** The screen gets through to this viewer right now. */
export function isReached(status: PresenterPeerStatus | undefined): boolean {
  return status?.connectionState === 'connected' && !isRecovering(status.recovery);
}

/** How well a viewer is reached, in words anyone understands. */
export function viewerConnection(status: PresenterPeerStatus | undefined): ViewerConnection {
  if (!status) return { words: 'Connecting…', tone: 'waiting' };
  // A disconnected link often returns by itself, and recovery starts if it does not.
  if (isRecovering(status.recovery) || status.connectionState === 'disconnected') {
    return { words: 'Reconnecting…', tone: 'weak' };
  }
  if (status.connectionState === 'failed') return { words: 'Connection lost', tone: 'lost' };
  if (status.connectionState !== 'connected') return { words: 'Connecting…', tone: 'waiting' };
  return status.weak ? { words: 'Weak connection', tone: 'weak' } : { words: 'Good connection', tone: 'good' };
}
