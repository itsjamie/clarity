import { TEXT_PROFILES } from '@/lib/webrtc/profiles';

import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';
import { viewerConnection } from './viewer-connection';

function status(patch: Partial<PresenterPeerStatus>): PresenterPeerStatus {
  return {
    peerId: 'viewer', connectionState: 'connected', iceState: 'connected', signalingState: 'stable',
    profile: TEXT_PROFILES[0]!, qualityNote: null, weak: false, iceRestartCount: 0, recovery: { kind: 'healthy' },
    ...patch,
  };
}

describe('a viewer’s connection in words', () => {
  it.each([
    ['nothing is known yet', undefined, 'Connecting…'],
    ['it is being set up', status({ connectionState: 'connecting' }), 'Connecting…'],
    ['it works', status({}), 'Good connection'],
    ['it holds the picture back', status({ weak: true }), 'Weak connection'],
    ['a weak one is built again', status({ connectionState: 'connecting', weak: true }), 'Connecting…'],
    ['the link dropped a moment ago', status({ connectionState: 'disconnected' }), 'Reconnecting…'],
    ['it is being recovered', status({ connectionState: 'failed', recovery: { kind: 'restarting', attempt: 1 } }), 'Reconnecting…'],
    ['it failed', status({ connectionState: 'failed' }), 'Connection lost'],
  ] as const)('when %s', (_when, peer, words) => {
    expect(viewerConnection(peer).words).toBe(words);
  });
});
