import type { Page } from '@playwright/test';

type TestWindow = Window & { peers: RTCPeerConnection[]; captures: MediaStreamTrack[] };
export async function observeVoice(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as TestWindow;
    w.peers = [];
    w.captures = [];
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(config?: RTCConfiguration) {
        super(config);
        w.peers.push(this);
      }
    };
    const capture = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = async constraints => {
      const stream = await capture(constraints);
      w.captures.push(...stream.getAudioTracks());
      return stream;
    };
  });
}

export function liveMics(page: Page) {
  return page.evaluate(() => (window as unknown as TestWindow).captures.filter(t => t.readyState === 'live').length);
}

export function receivedEnergy(page: Page) {
  return page.evaluate(async () => {
    let energy = 0;
    for (const peer of (window as unknown as TestWindow).peers) {
      if (peer.connectionState !== 'connected') continue;
      (await peer.getStats()).forEach((row: { type: string; kind?: string; totalAudioEnergy?: number }) => {
        if (row.type === 'inbound-rtp' && row.kind === 'audio') energy += row.totalAudioEnergy ?? 0;
      });
    }
    return energy;
  });
}
