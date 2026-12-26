import type { Page } from '@playwright/test';

type TestWindow = Window & {
  peers: RTCPeerConnection[];
  routes?: number[];
  captures: MediaStreamTrack[];
  relayState: Map<RTCPeerConnection, () => { expiry: number; renewed: boolean; fresh: boolean }>;
};
type SignalingWindow = TestWindow & { groupSockets: WebSocket[]; dropVoice?: () => void; dropPeers?: () => void };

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
        if (path === '/api/v1/voice/peers') w.dropPeers = () => this.close(4100);
      }
    };
  });
}

export function dropSignaling(page: Page, mediaOnly: boolean | 'peers' = false) {
  return page.evaluate(onlyMedia => {
    const w = window as unknown as SignalingWindow;
    const socket = w.groupSockets.at(-1);
    if (socket?.readyState !== WebSocket.OPEN) throw new Error('No open group socket');
    if (onlyMedia === 'peers') {
      if (!w.dropPeers) throw new Error('Missing peer signaling connection');
      w.dropPeers();
    } else if (onlyMedia) {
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

export async function observeVoice(page: Page, relay?: 'udp' | 'tcp' | 'tls', ports?: number[]) {
  await page.addInitScript(({ transport, ports, sfu }) => {
    const w = window as unknown as TestWindow;
    w.peers = [];
    w.routes = ports;
    // The constrained-link fixture redirects the SFU port into its local
    // network emulator. Opt in for this participant before joining.
    if (ports) sessionStorage.setItem('clarity:test:force-relay', 'enabled');
    w.captures = [];
    w.relayState = new Map();
    let latestExpiry = 0;
    const filter = (config?: RTCConfiguration): RTCConfiguration | undefined => {
      if (!transport) return config;
      const iceServers = (config?.iceServers ?? []).flatMap(server => {
        const urls = [server.urls].flat().filter(url => transport === 'tls'
          ? url.startsWith('turns:') && url.endsWith('?transport=tcp')
          : url.startsWith('turn:') && url.endsWith('?transport=' + transport));
        return urls.length ? [{ ...server, urls }] : [];
      });
      return { ...config, iceServers, iceTransportPolicy: 'relay' };
    };
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(config?: RTCConfiguration) {
        super(filter(config));
        w.peers.push(this);
        const port = w.routes?.shift();
        if (port) {
          const route = (s: string) => s.replaceAll(sfu + ' 17882 typ host', '127.0.0.1 ' + port + ' typ host');
          const add = this.addIceCandidate.bind(this);
          this.addIceCandidate = candidate => {
            if (!candidate?.candidate) return add(candidate);
            const { candidate: value, sdpMid, sdpMLineIndex, usernameFragment } = candidate;
            return add({ candidate: route(value), sdpMid, sdpMLineIndex, usernameFragment });
          };
          const describe = this.setRemoteDescription.bind(this);
          this.setRemoteDescription = description => describe({
            type: description.type, sdp: route(description.sdp ?? ''),
          });
        }
        if (!transport) return;
        const server = () => this.getConfiguration().iceServers?.[0];
        const expiry = () => Number(server()?.username?.split(':')[0]);
        const initial = expiry();
        const initialCredential = server()?.credential;
        const fresh = !!initialCredential && initial >= latestExpiry && initial * 1000 > Date.now();
        w.relayState.set(this, () => {
          const current = expiry();
          if (Number.isFinite(current)) latestExpiry = Math.max(current, latestExpiry);
          return {
            expiry: current,
            fresh,
            renewed: initial * 1000 <= Date.now() && current > initial &&
              !!server()?.credential && initialCredential !== server()?.credential,
          };
        });
      }
      override setConfiguration(config?: RTCConfiguration) {
        super.setConfiguration(filter(config));
      }
    };
    const capture = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = async constraints => {
      const stream = await capture(constraints);
      w.captures.push(...stream.getAudioTracks());
      return stream;
    };
  }, { transport: relay, ports, sfu: process.env.CLARITY_VOICE_REMOTE_IP || '127.0.0.1' });
}

export function replaceRoutes(page: Page, ports: number[]) {
  return page.evaluate(routes => { (window as unknown as TestWindow).routes = routes; }, ports);
}

// Exercise the installed-client path with a real LiveKit connection. An
// older viewer never claims the separate peer ticket on the group grant.
export async function withoutPeerTicket(page: Page, acceptServer = true, screenControl = false) {
  if (acceptServer) await page.addInitScript(() => sessionStorage.setItem('clarity:test:force-relay', 'enabled'));
  await page.routeWebSocket('**/api/v1/groups*', socket => {
    const server = socket.connectToServer();
    server.onMessage(data => {
      if (typeof data !== 'string' || !data.includes('"peerTicket"')) return socket.send(data);
      const frame = JSON.parse(data) as { result?: { reply?: { type: string; peerTicket?: string; screenTicket?: string } } };
      if (frame.result?.reply?.type === 'voiceJoined') {
        delete frame.result.reply.peerTicket;
        if (!screenControl) delete frame.result.reply.screenTicket;
      }
      socket.send(JSON.stringify(frame));
    });
  });
}

/** Count fresh RTP bytes on the selected path. In the constrained lab
 * the viewer reaches the SFU through the shaper's own loopback ports.
 * Historical reports and idle transceivers carry no weight. */
export async function mediaPaths(page: Page, direction: 'outbound' | 'inbound' = 'outbound', serverPorts = [17882]) {
  return page.evaluate(async ({ direction, serverPorts }) => {
    type Row = {
      type: string; id: string; kind?: string; port?: number; selectedCandidatePairId?: string;
      remoteCandidateId?: string; bytesSent?: number; bytesReceived?: number;
    };
    const active = { direct: [] as string[], server: [] as string[] };
    const bytes = direction === 'inbound' ? 'bytesReceived' : 'bytesSent';
    await Promise.all((window as unknown as TestWindow).peers.map(async pc => {
      if (pc.connectionState !== 'connected') return;
      const previous: ReadonlyMap<string, Row> = await pc.getStats();
      await new Promise(resolve => setTimeout(resolve, 350));
      if (pc.connectionState !== 'connected') return;
      const stats: ReadonlyMap<string, Row> = await pc.getStats();
      const rows = [...stats.values()];
      const transport = rows.find(s => s.type === 'transport' && s.selectedCandidatePairId);
      const pair = transport?.selectedCandidatePairId && stats.get(transport.selectedCandidatePairId);
      const remote = pair && pair.remoteCandidateId && stats.get(pair.remoteCandidateId);
      if (!remote || !remote.port) return;
      for (const row of rows) {
        if (row.type !== direction + '-rtp' || !row.kind ||
            (row[bytes] ?? 0) <= (previous.get(row.id)?.[bytes] ?? 0)) continue;
        const list = serverPorts.includes(remote.port) ? active.server : active.direct;
        if (direction === 'inbound' || !list.includes(row.kind)) list.push(row.kind);
      }
    }));
    return { direct: active.direct.sort(), server: active.server.sort() };
  }, { direction, serverPorts });
}

export async function packetShaper(page: Page) {
  const control = await page.context().newCDPSession(page);
  await control.send('Network.enable');
  // Chromium needs a nonzero delay to activate the shaper. Configure the
  // packet loss before the peer transports are created, leaving stats intact.
  const loss = (packetLoss: number) => control.send('Network.emulateNetworkConditionsByRule', {
    matchedNetworkConditions: packetLoss
      ? [{ urlPattern: '', latency: 5, downloadThroughput: -1, uploadThroughput: -1, packetLoss }] : [],
  });
  return { loss, detach: () => control.detach() };
}

export function receivedLoss(page: Page, kind: 'audio' | 'video') {
  return page.evaluate(async kind => {
    let count = 0;
    for (const pc of (window as unknown as TestWindow).peers) {
      if (pc.connectionState !== 'connected') continue;
      (await pc.getStats()).forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.kind === kind) count += row.packetsLost ?? 0;
      });
    }
    return count;
  }, kind);
}

// Count simultaneous uploads independently of the path check. The layers
// of one simulcast publication belong to a single sender.
export function sendingCopies(page: Page, kind: 'audio' | 'video') {
  return page.evaluate(kind => (window as unknown as TestWindow).peers
    .filter(pc => pc.connectionState === 'connected')
    .flatMap(pc => pc.getSenders())
    .filter(s => s.track?.kind === kind && s.track.readyState === 'live').length, kind);
}

/** Use only on a muted publisher. Count RTP payload, including any display
 * audio or black frames. ICE, DTLS and an idle SDP sender don't count. */
export function screenUpload(page: Page) {
  return page.evaluate(async () => {
    const totals = { video: 0, audio: 0, senders: 0 };
    for (const pc of (window as unknown as TestWindow).peers) {
      if (pc.connectionState === 'closed') continue;
      totals.senders += pc.getSenders().filter(s => s.track?.readyState === 'live').length;
      const stats: ReadonlyMap<string, RTCOutboundRtpStreamStats> = await pc.getStats();
      for (const row of stats.values()) {
        if (row.type !== 'outbound-rtp') continue;
        if (row.kind === 'video') totals.video += row.bytesSent ?? 0;
        if (row.kind === 'audio') totals.audio += row.bytesSent ?? 0;
      }
    }
    return totals;
  });
}

// Use selected pairs, not the set of gathered candidates. Keep all TURN
// secrets, SDP and addresses inside the synthetic browser context.
export function voicePath(page: Page, transport: 'udp' | 'tcp' | 'tls') {
  return page.evaluate(async protocol => {
    const w = window as unknown as TestWindow;
    const ids: number[] = [];
    const media: number[] = [];
    let verified = true;
    let renewed = true;
    let sent = 0;
    let energy = 0;
    for (const [index, peer] of w.peers.entries()) {
      if (peer.connectionState !== 'connected') continue;
      ids.push(index);
      const credentials = w.relayState.get(peer)?.();
      if (!credentials?.fresh || !(credentials.expiry * 1000 > Date.now())) verified = false;
      if (!credentials?.renewed) renewed = false;
      let selected = 0;
      const previous = { sent, energy };
      const stats = await peer.getStats();
      stats.forEach((row: { type: string; kind?: string; selectedCandidatePairId?: string;
        totalAudioEnergy?: number; bytesSent?: number }) => {
        if (row.type === 'inbound-rtp' && row.kind === 'audio') energy += row.totalAudioEnergy ?? 0;
        if (row.type === 'outbound-rtp' && row.kind === 'audio') sent += row.bytesSent ?? 0;
        if (row.type !== 'transport' || !row.selectedCandidatePairId) return;
        selected++;
        const pair = stats.get(row.selectedCandidatePairId) as { localCandidateId: string; state: string } | undefined;
        const candidate = pair && stats.get(pair.localCandidateId) as
          { candidateType: string; relayProtocol: string } | undefined;
        if (pair?.state !== 'succeeded' || candidate?.candidateType !== 'relay' ||
            candidate.relayProtocol !== protocol) verified = false;
      });
      if (!selected) verified = false;
      if (sent > previous.sent || energy > previous.energy) media.push(index);
    }
    return { ids, media, verified: ids.length > 0 && verified, renewed, sent, energy };
  }, transport);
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
