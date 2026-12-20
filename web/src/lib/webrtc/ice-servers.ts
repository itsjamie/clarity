import type { IceConfiguration } from '@/generated/protocol';

// Bound the backlog while waiting for remote SDP. Keep the earliest candidates.
export const MAX_PENDING_CANDIDATES = 128;

export function toRtcIceServers(configuration: IceConfiguration): RTCIceServer[] {
  return configuration.iceServers.map((server) => ({
    urls: server.urls,
    ...(server.username ? { username: server.username } : {}),
    ...(server.credential ? { credential: server.credential } : {}),
  }));
}

/** Keep the selected pair alive. A later ICE restart retries a rejected update. */
export function updateIceServers(peer: RTCPeerConnection, configuration: IceConfiguration): boolean {
  try {
    peer.setConfiguration({ ...peer.getConfiguration(), iceServers: toRtcIceServers(configuration) });
    return true;
  } catch {
    // A closing peer or rejected credential must not interrupt other peers.
    return false;
  }
}
