import type { Page } from '@playwright/test';

type TestWindow = Window & { peers: RTCPeerConnection[]; captures: MediaStreamTrack[] };
type SignalingWindow = TestWindow & { groupSockets: WebSocket[]; dropVoice?: () => void };

// Scope the interruption to this document's group control connection.
// Keep the real browser sockets and never collect voice URLs or payloads.
export async function observeSignaling(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as SignalingWindow;
    w.groupSockets = [];
    window.WebSocket = class extends WebSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols);
        const path = new URL(this.url).pathname;
        if (path === '/api/v1/groups') w.groupSockets.push(this);
        if (path.startsWith('/api/v1/voice/rtc')) w.dropVoice = () => this.close(4100);
      }
    };
  });
}

export function dropSignaling(page: Page, mediaOnly = false) {
  return page.evaluate(onlyMedia => {
    const w = window as unknown as SignalingWindow;
    const socket = w.groupSockets.at(-1);
    if (socket?.readyState !== WebSocket.OPEN) throw new Error('No open group socket');
    if (onlyMedia) {
      if (!w.dropVoice) throw new Error('Missing media connection');
      w.dropVoice();
    } else socket.close(4100, 'Test interruption');
    return { sockets: w.groupSockets.length, peers: w.peers.length, captures: w.captures.length };
  }, mediaOnly);
}

export function recoveryCounts(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as SignalingWindow;
    return { sockets: w.groupSockets.length, peers: w.peers.length, captures: w.captures.length };
  });
}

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
