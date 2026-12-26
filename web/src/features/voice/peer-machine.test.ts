import { describe, expect, it } from 'vitest';
import type { PeerLink, PeerMedia } from '@/generated/protocol';
import { MAX_PENDING_CANDIDATES } from '@/lib/webrtc/ice-servers';
import { available, displayAudioSdp, negotiate, outbound, pressure, routing, samplePressure, screenUpload, summary, type Layout, type Negotiation } from './peer-machine';

const media: PeerMedia = { microphone: true, screen: { kind: 'live', id: 'share', sound: true } };
const link: PeerLink = {
  publisher: 'p', subscriber: 's', source: { kind: 'screen', id: 'p/share', sound: true },
  route: { kind: 'peer', id: 'current' }, saving: false,
};
const layout: Layout = {
  kind: 'layout', legacy: [], members: [{ identity: 'p', media }], links: [link], preference: 'automatic',
};
const welcome = { kind: 'welcome', identity: 'p' } as const;

describe('screen uploads', () => {
  const off = { kind: 'off' };
  const sending = { kind: 'sending', id: 'share' };
  const server = { ...link, route: { kind: 'requested' } } as const;
  const legacy: Layout = { ...layout, legacy: ['old'], preference: 'server', links: [] };

  it('never sends the screen for a direct watch, an incoming link, a microphone or a preference alone', () => {
    expect(screenUpload(layout, 'p', media)).toEqual(off);
    expect(screenUpload({ ...layout, links: [server] }, 's', media)).toEqual(off);
    expect(screenUpload({ ...layout, preference: 'server', links: [] }, 'p', media)).toEqual(off);
    expect(screenUpload({ ...layout, links: [{ ...server, source: { kind: 'microphone' } }] }, 'p', media)).toEqual(off);
  });

  it('only announces to opted-in older clients until their video is watched', () => {
    const announced = { kind: 'announced', id: 'share', paused: false };
    expect(screenUpload({ ...legacy, preference: 'automatic' }, 'p', media)).toEqual(off);
    expect(screenUpload(legacy, 'p', media)).toEqual(announced);
    const watched: Layout = { ...legacy, links: [{ ...link, subscriber: 'old', route: { kind: 'legacy' } }] };
    expect(screenUpload(watched, 'p', media)).toEqual(sending);
    expect(screenUpload(watched, 'p', { ...media, screen: { kind: 'paused', id: 'share', sound: true } }))
      .toEqual({ ...announced, paused: true });
    expect(screenUpload(watched, 'p', { ...media, screen: { kind: 'off' } })).toEqual(off);
    expect(screenUpload(legacy, 'p', media)).toEqual(announced);
  });

  it('one current server viewer is enough, and the last one revokes both tracks', () => {
    const second = { ...link, subscriber: 'second', route: { kind: 'capacity' } } as const;
    for (const links of [[server, second], [link, second], [server]]) {
      expect(screenUpload({ ...layout, links }, 'p', media)).toEqual(sending);
    }
    for (const screen of [
      { kind: 'live', id: 'replacement', sound: true }, { kind: 'live', id: 'share', sound: false },
      { kind: 'paused', id: 'share', sound: true }, { kind: 'off' },
    ] as const) expect(screenUpload({ ...layout, links: [server] }, 'p', { ...media, screen })).toEqual(off);
    expect(screenUpload(layout, 'p', media)).toEqual(off);
  });
});

describe('group media signaling', () => {
  it('only accepts one welcome and layouts addressed to this admission', () => {
    const opening = { kind: 'opening' } as const;
    const joined = routing(opening, welcome);
    expect(joined.kind).toBe('joined');
    expect(routing(opening, layout).kind).toBe('closed');
    expect(routing(opening, { ...welcome, identity: '' }).kind).toBe('closed');
    expect(routing(joined, welcome).kind).toBe('closed');
    const live = routing(joined, layout);
    expect(live).toEqual({ kind: 'joined', identity: 'p', layout });
    expect(routing(live, { ...layout, members: [] }).kind).toBe('closed');
    for (const invalid of [{ ...link, publisher: 'stranger' }, { ...link, subscriber: 'p' }]) {
      expect(routing(live, { ...layout, links: [invalid] }).kind).toBe('closed');
    }
    expect(routing(live, { ...layout, links: [] })).toMatchObject({ layout: { links: [] } });
    const closed = routing(live, { kind: 'close' });
    expect(routing(closed, welcome)).toEqual(closed);
    expect(routing(closed, layout)).toEqual(closed);
  });

  it('rejects late permissions for muted, paused, replaced and withdrawn tracks', () => {
    const mic: PeerLink = { ...link, source: { kind: 'microphone' } };
    expect(available(mic, 'p', media)).toBe(true);
    expect(available(mic, 'p', { ...media, microphone: false })).toBe(false);
    expect(available(link, 'p', media)).toBe(true);
    expect(available(link, 's', { microphone: false, screen: { kind: 'off' } })).toBe(true);
    for (const screen of [
      { kind: 'paused', id: 'share', sound: true }, { kind: 'off' },
      { kind: 'live', id: 'other', sound: true }, { kind: 'live', id: 'share', sound: false },
    ] as const) expect(available(link, 'p', { ...media, screen })).toBe(false);
  });

  it('counts the media routes independently of the control connection', () => {
    expect(summary(layout)).toMatchObject({ peer: 1, server: 0, limited: false });
    const older: Layout = { ...layout, legacy: ['old'], links: [] };
    expect(summary(older, 1).server).toBe(0);
    expect(summary({ ...older, preference: 'server' }, 0).server).toBe(0);
    expect(summary({ ...older, preference: 'server' }, 1)).toMatchObject({ peer: 0, server: 1, limited: false });
    expect(summary({ ...layout, links: [link, { ...link, route: { kind: 'capacity' } }] }))
      .toMatchObject({ peer: 1, server: 1, limited: true });
    expect(summary({ ...layout, preference: 'server', links: [{ ...link, route: { kind: 'requested' } }] }))
      .toMatchObject({ preference: 'server', peer: 0, server: 1, limited: false });
  });

  for (const kind of ['offer', 'answer'] as const) {
    it('applies a single ' + kind + ' before trickled candidates, ignoring duplicates and late arrivals', () => {
      const ice = { kind: 'candidate', line: 0, value: 'candidate:one' } as const;
      const initial: Negotiation = { kind, candidates: [] };
      const queued = negotiate(initial, ice);
      expect(queued.candidates).toEqual([]);
      expect(negotiate(queued.state, { kind: kind === 'offer' ? 'answer' : 'offer', sdp: 'bad' }).state).toBe(queued.state);
      const full = { kind, candidates: Array.from({ length: MAX_PENDING_CANDIDATES }, () => ice) };
      expect(negotiate(full, ice).state).toBe(full);
      const accepted = negotiate(queued.state, { kind, sdp: 'first' });
      expect(accepted).toEqual({ state: { kind: 'ready' }, description: { type: kind, sdp: 'first' }, candidates: [ice] });
      expect(negotiate(accepted.state, { kind, sdp: 'again' }).description).toBeUndefined();
      expect(negotiate(accepted.state, ice).candidates).toEqual([ice]);
      const closed = negotiate(accepted.state, { kind: 'close' }).state;
      expect(negotiate(closed, ice)).toEqual({ state: { kind: 'closed' }, candidates: [] });
      expect(negotiate(closed, { kind, sdp: 'late' }).description).toBeUndefined();
    });
  }
});

it('negotiates stereo Opus only on the screen audio section and preserves other parameters', () => {
  const video = 'v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 97\r\na=fmtp:97 apt=96\r\n';
  const sound = 'm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n';
  expect(displayAudioSdp(video, 'stereo')).toBe(video);
  const params = 'a=fmtp:111 useinbandfec=1;sprop-stereo=1;stereo=0\r\n';
  const result = displayAudioSdp(video + sound + params, 'stereo');
  expect(result).toBe(video + sound + params.replace(';stereo=0', ';stereo=1'));
  expect(displayAudioSdp(result, 'stereo')).toBe(result);
  expect(displayAudioSdp(sound, 'sprop-stereo')).toBe(sound + 'a=fmtp:111 sprop-stereo=1\r\n');
});

it('measures fresh outbound RTP only, including microphone loss and browser bandwidth limits', () => {
  const previous = { id: 'audio', packets: 100, reports: 11, lost: 5, limited: false };
  const sample = { ...previous, packets: 200, reports: 12, lost: 10 };
  const reports = new Map([
    ['audio', { type: 'outbound-rtp', kind: 'audio', id: 'audio', packetsSent: 200 }],
    ['video', { type: 'outbound-rtp', kind: 'video', id: 'video', packetsSent: 300, qualityLimitationReason: 'bandwidth' }],
    ['other', { type: 'remote-inbound-rtp', localId: 'other', reportsReceived: 40, packetsLost: 400 }],
    ['feedback', { type: 'remote-inbound-rtp', localId: 'audio', reportsReceived: 12, packetsLost: 10 }],
  ]) as RTCStatsReport;
  expect(outbound(reports, false)).toEqual(sample);
  expect(outbound(reports, true)).toMatchObject({ id: 'video', limited: true });
  expect(pressure(sample)).toBeUndefined();
  expect(pressure(sample, previous)).toBe(true);
  expect(pressure({ ...sample, lost: 9 }, previous)).toBe(false);
  expect(pressure({ ...sample, reports: 11 }, previous)).toBeUndefined();
  expect(pressure({ ...sample, packets: 104 }, previous)).toBeUndefined();
  expect(pressure({ ...sample, packets: 42 }, previous)).toBeUndefined();
  expect(pressure({ ...sample, id: 'other' }, previous)).toBeUndefined();
  expect(pressure({ ...sample, limited: true, lost: undefined }, previous)).toBe(true);
});

it('uses each Chromium receiver report once, even when audio reports span several polls', () => {
  const sample = (packetsSent: number, timestamp: number, fractionLost: number) => outbound(new Map([
    ['a', { type: 'outbound-rtp', kind: 'audio', id: 'a', packetsSent }],
    ['r', { type: 'remote-inbound-rtp', localId: 'a', timestamp, fractionLost, packetsLost: 9 }],
  ]), false)!;
  const first = sample(100, 5500, 0.1);
  expect(samplePressure(first)).toEqual({ baseline: first, limited: undefined });
  const repeat = samplePressure(sample(200, 5500, 0.1), first);
  expect(repeat).toEqual({ baseline: first, limited: undefined });
  const next = sample(400, 12800, 13 / 256);
  expect(samplePressure(next, repeat.baseline)).toEqual({ baseline: next, limited: true });
  expect(pressure(sample(600, 16800, 12 / 256), next)).toBe(false);
  expect(pressure(sample(650, 12600, 0.6), next)).toBeUndefined();
});

it('preserves the last fresh counter until the next report and resets it on replacement', () => {
  const first = { id: 'a', packets: 100, reports: 1, lost: 0, limited: false };
  const later = { ...first, packets: 300 };
  expect(samplePressure(later, first).baseline).toBe(first);
  expect(pressure({ ...later, packets: 400, reports: 2, lost: 6 }, first)).toBe(false);
  const start = { ...first, lost: undefined, reports: undefined };
  expect(samplePressure(first, start)).toEqual({ baseline: first, limited: undefined });
  expect(samplePressure(first, later)).toEqual({ baseline: first, limited: undefined });
  expect(samplePressure(first, { ...first, id: 'old' })).toEqual({ baseline: first, limited: undefined });
  expect(samplePressure(undefined, first)).toEqual({ baseline: undefined, limited: undefined });
});
