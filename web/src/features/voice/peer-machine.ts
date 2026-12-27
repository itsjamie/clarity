import type { MediaPreference, PeerEvent, PeerLink, PeerMedia, PeerSignal, ScreenUpload } from '@/generated/protocol';
import { MAX_PENDING_CANDIDATES } from '@/lib/webrtc/ice-servers';

export type Layout = Extract<PeerEvent, { kind: 'layout' }>;

/** Opening accepts a single welcome for this grant. Subsequent layouts replace
 * the full set of links. Closing is terminal, including for late ICE and stats. */
export type Routing =
  | { kind: 'opening' }
  | { kind: 'joined'; identity: string; layout: Layout }
  | { kind: 'closed' };

export function routing(state: Routing, event: Exclude<PeerEvent, { kind: 'signal' }> | { kind: 'close' }): Routing {
  if (state.kind === 'closed' || event.kind === 'close') return { kind: 'closed' };
  if (state.kind === 'opening' && event.kind === 'welcome' && event.identity) {
    return { kind: 'joined', identity: event.identity, layout: { kind: 'layout', members: [], legacy: [], links: [], preference: 'automatic' } };
  }
  if (state.kind === 'joined' && event.kind === 'layout' && event.members.some(m => m.identity === state.identity)
    && event.links.every(l => (l.publisher === state.identity) !== (l.subscriber === state.identity))) {
    return { ...state, layout: event };
  }
  return { kind: 'closed' };
}

export type RouteSummary = {
  preference: MediaPreference;
  peer: number;
  server: number;
  limited: boolean;
  legacy: boolean;
};

export function summary(layout: Layout, legacySubscriptions = 0): RouteSummary {
  const { links, preference } = layout;
  const peer = links.filter(l => l.route.kind === 'peer').length;
  // Older senders have no outgoing peer layout. Account for their active
  // subscriptions only when the local user has enabled forwarding.
  const incoming = preference === 'server' && layout.legacy.length ? legacySubscriptions : 0;
  return { preference, peer, server: links.length - peer + incoming, limited: links.some(l => l.route.kind === 'capacity'),
    legacy: layout.legacy.length > 0 };
}

/** Only a matching local capture can supply a link. An old publication
 * cannot start sending a newly selected source after stop. */
export function available(link: PeerLink, identity: string, media: PeerMedia) {
  if (link.publisher !== identity) return true;
  if (link.source.kind === 'microphone') return media.microphone;
  return media.screen.kind === 'live' && link.source.id === identity + '/' + media.screen.id
    && link.source.sound === media.screen.sound;
}

/** Recompute on each layout or local capture change. Off needs no SFU
 * publication. Announced lets older clients discover a screen over SDP
 * without its media. Only a current outgoing server route enters sending.
 * Pause, withdrawal and the last Stop revoke both picture and sound.
 * Closing the call discards the plan. */
export function screenUpload(layout: Layout, identity: string, media: PeerMedia): ScreenUpload {
  const { screen } = media;
  if (screen.kind === 'off') return { kind: 'off' };
  if (layout.links.some(link => link.publisher === identity && link.source.kind === 'screen'
    && link.route.kind !== 'peer' && available(link, identity, media))) {
    return { kind: 'sending', id: screen.id };
  }
  if (layout.preference === 'server' && layout.legacy.length) {
    return { kind: 'announced', id: screen.id, paused: screen.kind === 'paused' };
  }
  return { kind: 'off' };
}

export type Candidate = Extract<PeerSignal, { kind: 'candidate' }>;

/** The sender awaits one answer and the receiver awaits one offer.
 * ICE received before SDP queues in order. The accepted description drains
 * it once. A new negotiation always has a new link ID and a fresh machine. */
export type Negotiation =
  | { kind: 'offer' | 'answer'; candidates: Candidate[] }
  | { kind: 'ready' }
  | { kind: 'closed' };

export function negotiate(state: Negotiation, signal: PeerSignal | { kind: 'close' }): {
  state: Negotiation; description?: RTCSessionDescriptionInit; candidates: Candidate[];
} {
  if (state.kind === 'closed' || signal.kind === 'close') return { state: { kind: 'closed' }, candidates: [] };
  if (signal.kind === 'candidate') {
    if (state.kind === 'ready') return { state, candidates: [signal] };
    if (state.candidates.length === MAX_PENDING_CANDIDATES) return { state, candidates: [] };
    return { state: { ...state, candidates: [...state.candidates, signal] }, candidates: [] };
  }
  if (state.kind !== signal.kind) return { state, candidates: [] };
  return { state: { kind: 'ready' }, description: { type: signal.kind, sdp: signal.sdp }, candidates: state.candidates };
}

/** Each screen link has at most one audio line. Opus /2 alone still
 * defaults to mono. Negotiate stereo on that line alone, preserving the
 * other fmtp parameters and any different payloads in the same offer. */
export function displayAudioSdp(sdp: string, parameter: 'stereo' | 'sprop-stereo'): string {
  const lines = sdp.split(/\r?\n/u);
  const start = lines.findIndex(line => line.startsWith('m=audio '));
  if (start < 0) return sdp;
  const next = lines.findIndex((line, index) => index > start && line.startsWith('m='));
  const audio = lines.slice(start, next < 0 ? undefined : next);
  const index = audio.findIndex(line => /^a=rtpmap:\d+ opus\/48000\/2$/iu.test(line));
  if (index < 0) return sdp;
  const payload = audio[index]!.split(' ')[0]!.slice('a=rtpmap:'.length);
  const prefix = 'a=fmtp:' + payload + ' ';
  const fmtp = audio.findIndex(line => line.startsWith(prefix));
  const flag = parameter + '=1';
  if (fmtp < 0) lines.splice(start + index + 1, 0, prefix + flag);
  else {
    const fields = audio[fmtp]!.slice(prefix.length).split(';').filter(x => !x.trim().startsWith(parameter + '='));
    lines[start + fmtp] = prefix + [...fields, flag].join(';');
  }
  return lines.join(sdp.includes('\r\n') ? '\r\n' : '\n');
}

export type OutboundSample = {
  id: string; packets: number; reports?: number; lost?: number; fraction?: number; limited: boolean;
};

/** One stats read per direct sender and interval. Count fresh packets only.
 * Quality reduction requested by a viewer isn't evidence of congestion. */
export function outbound(report: RTCStatsReport, video: boolean): OutboundSample | undefined {
  type Sample = {
    id: string; type: string; kind?: string; localId?: string; qualityLimitationReason?: string;
    packetsSent?: number; reportsReceived?: number; timestamp?: number; packetsLost?: number; fractionLost?: number;
  };
  const source: ReadonlyMap<string, Sample> = report;
  const rows = [...source.values()];
  const sent = rows.find(row => row.type === 'outbound-rtp' && row.kind === (video ? 'video' : 'audio'));
  if (sent?.packetsSent === undefined || !Number.isFinite(sent.packetsSent)) return;
  const feedback = rows.find(row => row.type === 'remote-inbound-rtp' && row.localId === sent.id);
  // Chromium timestamps remote-inbound-rtp when a report arrives and
  // omits reportsReceived. Repeated stats queries can return the same block.
  return { id: sent.id, packets: sent.packetsSent, reports: feedback?.reportsReceived ?? feedback?.timestamp,
    lost: feedback?.packetsLost, fraction: feedback?.fractionLost, limited: sent.qualityLimitationReason === 'bandwidth' };
}

export function pressure(current: OutboundSample, prior?: OutboundSample) {
  if (!prior || current.id !== prior.id || current.packets - prior.packets < 10) return;
  if (current.limited) return true;
  if (current.reports !== undefined && prior.reports !== undefined && current.reports <= prior.reports) return;
  if (current.fraction !== undefined && Number.isFinite(current.fraction)) return current.fraction >= 0.05;
  if (prior.lost === undefined || current.lost === undefined) return;
  return (current.lost - prior.lost) / (current.packets - prior.packets) >= 0.05;
}

/** Keep the packet counter paired with its report across polls. If only
 * cumulative losses are available, a stale report must not shorten the
 * denominator of the next loss estimate. A new sender starts from scratch. */
export function samplePressure(current: OutboundSample | undefined, prior?: OutboundSample) {
  const limited = current && pressure(current, prior);
  const reset = !prior || !current || prior.id !== current.id || current.packets < prior.packets;
  const baseline = reset || limited !== undefined || prior.lost === undefined && current.lost !== undefined ? current : prior;
  return { baseline, limited };
}
