declare global {
  interface Window {
    relayProbe: () => { renewed: boolean; restarted: boolean };
  }
}

// Inspect the actual configuration and negotiated ICE generation without
// exposing credentials, SDP or candidate addresses to the test runner.
export function monitorRelay(relay: boolean): void {
  if (relay) sessionStorage.setItem('clarity:test:force-relay', 'enabled');
  const NativePeer = window.RTCPeerConnection;
  window.RTCPeerConnection = class extends NativePeer {
    constructor(configuration?: RTCConfiguration) {
      super(configuration);
      const expiry = () => Number(this.getConfiguration().iceServers?.[0]?.username?.split(':')[0]);
      const firstExpiry = expiry();
      const generation = () => this.currentLocalDescription?.sdp.match(/^a=ice-ufrag:(.+)$/mu)?.[1];
      let firstGeneration: string | undefined;
      this.addEventListener('signalingstatechange', () => { firstGeneration ??= generation(); });
      window.relayProbe = () => ({
        renewed: Date.now() >= firstExpiry * 1000 && expiry() * 1000 > Date.now(),
        restarted: !!firstGeneration && !!generation() && generation() !== firstGeneration
          && this.connectionState === 'connected' && this.signalingState === 'stable',
      });
    }
  };
}
