import { createSocket } from 'node:dgram';
import { once } from 'node:events';
import { expect, type Locator, type Page } from '@playwright/test';
import { MotionTraffic, ViewerDownlink } from '../src/testing/viewer-downlink';
import { cappedPlayback, fullPlayback } from '../src/testing/capped-playback';
import { motionPattern, movingDetail } from '../src/testing/motion-pattern';
import { gapReading, worstConcealment } from '../src/testing/microphone-quality';
import { arriving, chooseQuality, screenFrom, screenStats, type ScreenQuality } from './groups-helper';

// An isolated downstream bottleneck shared by one viewer's transports.
// Only accept loopback clients. Remote trials use separate connected
// sockets to the configured SFU, never a destination supplied by a packet.
export async function viewerLink() {
  const sockets = [createSocket('udp4'), createSocket('udp4')];
  const remote = process.env.CLARITY_VOICE_REMOTE_IP;
  const upstream = remote ? sockets.map(() => createSocket('udp4')) : [];
  const all = [...sockets, ...upstream];
  const downlink = new ViewerDownlink();
  let motion: MotionTraffic | undefined;
  const disconnect = () => {
    downlink.discard();
    for (const socket of all) socket.removeAllListeners('message');
  };
  const close = () => {
    disconnect();
    for (const socket of all) socket.close();
  };
  const host = '127.0.0.1';
  const sfu = 17882;
  try {
    await Promise.all(sockets.map(async (socket, index) => {
      let client = 0;
      const receive = (packet: Buffer) => {
        if (!client) return;
        const deliver = () => socket.send(packet, client, host);
        if (motion) motion.receive(downlink, packet, deliver);
        else downlink.receive(packet.length, deliver);
      };
      const relay = upstream[index];
      if (relay && remote) {
        relay.on('message', receive);
        relay.connect(sfu, remote);
        await once(relay, 'connect');
      }
      socket.on('message', (packet, source) => {
        if (source.address !== host) return;
        if (!relay && source.port === sfu) return receive(packet);
        client ||= source.port;
        if (client !== source.port) return;
        if (relay) relay.send(packet);
        else socket.send(packet, sfu, host);
      });
      socket.bind(0, host);
      await once(socket, 'listening');
    }));
  } catch (error) {
    close();
    throw error;
  }
  return {
    ports: sockets.map(socket => socket.address().port),
    disconnect,
    close,
    limit: (rate: number) => downlink.limit(rate),
    counters: () => downlink.counters(),
    motionTraffic(ssrc: number) {
      motion ??= new MotionTraffic(ssrc);
      return motion.snapshot(ssrc);
    },
  };
}

export function glyphFidelity(locator: Locator) {
  return locator.evaluate((video: HTMLVideoElement) => {
    const canvas = document.createElement('canvas');
    canvas.width = 320;
    canvas.height = 32;
    const ctx = canvas.getContext('2d')!;
    const scale = video.videoWidth / 1920;
    ctx.drawImage(video, 32 * scale, 96 * scale, 320 * scale, 32 * scale, 0, 0, 320, 32);
    const actual = ctx.getImageData(0, 0, 320, 32).data;
    ctx.fillStyle = 'white';
    ctx.fillRect(0, 0, 320, 32);
    ctx.fillStyle = 'black';
    ctx.font = '14px monospace';
    ctx.fillText('let count = items.length + 17;', 10, 20);
    const reference = ctx.getImageData(0, 0, 320, 32).data;
    let ink = 0;
    let error = 0;
    for (let i = 0; i < reference.length; i += 4) {
      ink += 255 - reference[i]!;
      error += Math.abs(reference[i]! - actual[i]!);
    }
    return 1 - error / ink;
  });
}

type Link = Awaited<ReturnType<typeof viewerLink>>;

type LabWindow = Window & { peers: RTCPeerConnection[]; microphones?: string[] };

async function videoLayers(presenter: Page) {
  return presenter.evaluate(async () => {
    const layers = [];
    let availableKbps: number | undefined;
    for (const peer of (window as unknown as LabWindow).peers) {
      if (peer.connectionState !== 'connected') continue;
      for (const sender of peer.getSenders()) {
        if (sender.track?.kind !== 'video') continue;
        const report = await sender.getStats();
        report.forEach((row: RTCTransportStats) => {
          if (row.type !== 'transport' || !row.selectedCandidatePairId) return;
          const pair = report.get(row.selectedCandidatePairId) as RTCIceCandidatePairStats | undefined;
          if (pair?.availableOutgoingBitrate !== undefined) availableKbps = Math.round(pair.availableOutgoingBitrate / 1000);
        });
        for (const encoding of sender.getParameters().encodings) {
          let stats: RTCOutboundRtpStreamStats | undefined;
          report.forEach((row: RTCOutboundRtpStreamStats) => {
            if (row.type === 'outbound-rtp' && row.rid === encoding.rid) stats = row;
          });
          layers.push({ max: encoding.maxFramerate, cap: encoding.maxBitrate, active: encoding.active, fps: stats?.framesPerSecond,
            frames: stats?.framesEncoded, keys: stats?.keyFramesEncoded, bytes: stats?.bytesSent,
            limit: stats?.qualityLimitationReason });
        }
      }
    }
    return { availableKbps, layers };
  });
}

// Both presenters keep a fixed pair of encodings throughout the cap and
// recovery. Match by configured ceiling, independent of report order.
type Sender = Awaited<ReturnType<typeof videoLayers>>;
function layerRates(next: Sender, before: Sender, elapsed: number) {
  const layers = next.layers.map(layer => {
    const previous = before.layers.find(other => other.cap === layer.cap);
    if (!layer.cap || layer.bytes === undefined || previous?.bytes === undefined ||
        layer.bytes < previous.bytes || elapsed <= 0) throw new Error('Invalid screen sender counters');
    return { ...layer, kbps: Math.round((layer.bytes - previous.bytes) * 8 / elapsed) };
  });
  return { ...next, layers };
}

// Record both ends of a switch. The viewer readout averages two seconds
// and can still show the old rate after the high encoder has restarted.
export async function checkTextSwitch(presenter: Page, viewer: Page, person: string, cycle: number, mode: ScreenQuality) {
  const expected = arriving('1920 × 1080', mode === 'auto' ? '(?:[89]|1[0-2])' : '[1-6]');
  const text = screenFrom(viewer, person);
  const stats = await screenStats(viewer, person);
  const started = performance.now();
  const sample = async () => {
    const [sender, frames, readout] = await Promise.all([
      videoLayers(presenter),
      text.evaluate((video: HTMLVideoElement) => {
        const { totalVideoFrames, droppedVideoFrames } = video.getVideoPlaybackQuality();
        return totalVideoFrames - droppedVideoFrames;
      }),
      stats.textContent(),
    ]);
    return { ms: Math.round(performance.now() - started), frames, readout: readout ?? '', ...sender };
  };
  const before = await sample();
  const timeline = [before];
  // The choice stands above the measurements, which are of the last two seconds.
  await chooseQuality(viewer, person, mode);
  try {
    await expect.poll(async () => {
      const point = await sample();
      timeline.push(point);
      return point.frames > before.frames ? point.readout : 'waiting for a new frame';
    }, { timeout: 15_000, intervals: [250, 500, 750] }).toMatch(expected);
    expect(await glyphFidelity(text)).toBeGreaterThan(0.80);
  } finally {
    console.log('Text switch', cycle, mode, JSON.stringify(timeline));
  }
}

// Pin only microphone tracks before either presenter publishes display audio.
// Keep peer and track IDs inside Chromium.
export async function identifyMics(viewer: Page) {
  await expect.poll(() => viewer.evaluate(async () => {
    const w = window as unknown as LabWindow;
    const tracks: string[] = [];
    for (const peer of w.peers) {
      if (peer.connectionState !== 'connected') continue;
      (await peer.getStats()).forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.kind === 'audio' && row.trackIdentifier &&
            (row.totalAudioEnergy ?? 0) > 0) tracks.push(row.trackIdentifier);
      });
    }
    w.microphones = [...new Set(tracks)];
    return w.microphones.length;
  }), { timeout: 15_000 }).toBe(9);
}

async function sample(link: Link, motion: Locator) {
  const stats = await motion.evaluate(async (video: HTMLVideoElement, ports) => {
    const w = window as unknown as LabWindow;
    const rows = new Map<string, RTCInboundRtpStreamStats>();
    for (const peer of w.peers) {
      if (peer.connectionState !== 'connected') continue;
      const report = await peer.getStats();
      let verified = false;
      report.forEach((row: RTCInboundRtpStreamStats | RTCTransportStats) => {
        if (row.type === 'transport' && 'selectedCandidatePairId' in row && row.selectedCandidatePairId) {
          const pair = report.get(row.selectedCandidatePairId) as RTCIceCandidatePairStats;
          const remote = report.get(pair.remoteCandidateId) as { port: number; protocol: string };
          verified = pair.state === 'succeeded' && remote.protocol === 'udp' && ports.includes(remote.port);
        }
        if ('kind' in row && row.type === 'inbound-rtp') rows.set(row.trackIdentifier, row);
      });
      if (!verified) throw new Error('Media bypassed the viewer link');
    }
    const stream = video.srcObject;
    const track = stream instanceof MediaStream && stream.getVideoTracks()[0];
    const screen = track && rows.get(track.id);
    if (!screen || screen.framesDecoded === undefined || screen.keyFramesDecoded === undefined ||
        screen.framesReceived === undefined || screen.framesDropped === undefined || screen.nackCount === undefined ||
        screen.pliCount === undefined || screen.totalFreezesDuration === undefined ||
        screen.packetsLost === undefined || screen.packetsReceived === undefined ||
        screen.jitterBufferDelay === undefined || screen.jitterBufferEmittedCount === undefined) {
      throw new Error('Missing Motion receiver statistics');
    }
    const audioCounters = (id: string) => {
      const row = rows.get(id);
      if (!row || row.totalAudioEnergy === undefined || row.totalSamplesReceived === undefined ||
          row.bytesReceived === undefined || row.headerBytesReceived === undefined ||
          row.concealedSamples === undefined || row.packetsLost === undefined || row.jitter === undefined) {
        throw new Error('Missing audio receiver statistics');
      }
      return { bytes: row.bytesReceived + row.headerBytesReceived,
        energy: row.totalAudioEnergy, samples: row.totalSamplesReceived,
        concealed: row.concealedSamples, lost: row.packetsLost, jitter: row.jitter };
    };
    const mics = w.microphones!;
    const audio = mics.map(audioCounters);
    // Only the Text presenter shares sound. Exclude all nine pinned mics.
    const others = [...rows.keys()].filter(id => rows.get(id)?.kind === 'audio' && !mics.includes(id));
    const shared = others.length === 1 ? audioCounters(others[0]!) : undefined;
    return { audio, shared, ssrc: screen.ssrc, decoded: screen.framesDecoded, keys: screen.keyFramesDecoded,
      frames: screen.framesReceived, discarded: screen.framesDropped, nacks: screen.nackCount,
      retries: screen.retransmittedPacketsReceived,
      delay: screen.jitterBufferDelay, emitted: screen.jitterBufferEmittedCount,
      pli: screen.pliCount, frozen: screen.totalFreezesDuration,
      lost: screen.packetsLost, received: screen.packetsReceived };
  }, link.ports);
  expect(stats.audio).toHaveLength(9);
  return { ...link.counters(), ...stats };
}

// On a listener with no display subscriptions, count only microphones
// delivering fresh sound. Retired tracks can keep their old energy totals.
export function advancingMics(listener: Page) {
  return listener.evaluate(async () => {
    const w = window as unknown as LabWindow;
    const energy = async () => {
      const tracks = new Map<string, number>();
      for (const peer of w.peers) {
        if (peer.connectionState !== 'connected') continue;
        (await peer.getStats()).forEach((row: RTCInboundRtpStreamStats) => {
          if (row.type === 'inbound-rtp' && row.kind === 'audio' && row.trackIdentifier) {
            tracks.set(row.trackIdentifier, row.totalAudioEnergy ?? 0);
          }
        });
      }
      return tracks;
    };
    const before = await energy();
    await new Promise(resolve => setTimeout(resolve, 750));
    return [...await energy()].filter(([id, value]) => value > (before.get(id) ?? Infinity)).length;
  });
}

export async function verifyMediaPath(link: Link, motion: Locator) {
  const before = await sample(link, motion);
  await expect.poll(async () => {
    const after = await sample(link, motion);
    return after.audio.filter((row, i) => row.energy > before.audio[i]!.energy &&
      row.samples > before.audio[i]!.samples).length;
  }, { timeout: 10_000 }).toBe(9);
}

// A listener mute should stop exactly one microphone while the same
// presenter's display audio and the other eight speakers keep playing.
export async function verifyLocalMute(link: Link, motion: Locator) {
  await expect.poll(async () => {
    const before = await sample(link, motion);
    await motion.page().waitForTimeout(1000);
    const after = await sample(link, motion);
    if (!before.shared || !after.shared || after.shared.energy <= before.shared.energy) {
      throw new Error('Display sound interrupted by local microphone mute');
    }
    const delivered = after.audio.map((row, i) => row.bytes - before.audio[i]!.bytes);
    console.log('Microphone bytes in one second with one local mute', delivered);
    return after.audio.filter((row, i) => delivered[i]! > 0 && row.energy > before.audio[i]!.energy).length === 8
      ? delivered.filter(bytes => bytes === 0).length : 0;
  }, { timeout: 8000 }).toBe(1);
}

// The muted share remains subscribed. Check actual receiver traffic, not
// the muted element, and require the microphones to keep advancing.
export async function mutedShareBytes(link: Link, motion: Locator) {
  const before = await sample(link, motion);
  await motion.page().waitForTimeout(1000);
  const after = await sample(link, motion);
  if (!before.shared || !after.shared) throw new Error('Missing muted display receiver');
  expect(after.audio.every((row, i) => row.energy > before.audio[i]!.energy)).toBe(true);
  return after.shared.bytes - before.shared.bytes;
}

async function readPattern(motion: Locator) {
  const rows = await motion.evaluate((v: HTMLVideoElement) => {
    if (v.readyState < 2) return;
    const canvas = document.createElement('canvas');
    canvas.width = 960;
    canvas.height = 1;
    const ctx = canvas.getContext('2d', { willReadFrequently: true })!;
    const red = (y: number) => {
      ctx.drawImage(v, 0, y * v.videoHeight / 1080, v.videoWidth, 1, 0, 0, 960, 1);
      const data = ctx.getImageData(0, 0, 960, 1).data;
      return Array.from({ length: 960 }, (_, i) => data[4 * i]!);
    };
    return { marker: red(400), stripes: red(540) };
  });
  return rows && motionPattern(rows.marker, rows.stripes);
}

async function monitorGaps(viewer: Page) {
  // The packaged server permits only same-origin scripts. Test builds
  // emit the meter as a static asset. Vite serves its source directly.
  const moduleUrl = process.env.CLARITY_VOICE_REMOTE_IP ? '/assets/voice-gaps.js' : '/scripts/voice-gaps.mjs';
  return viewer.evaluateHandle(async url => {
    const w = window as unknown as LabWindow;
    // A send-only transceiver can have a live but unused receiver.
    const tracks: MediaStreamTrack[] = [];
    for (const peer of w.peers) {
      if (peer.connectionState !== 'connected') continue;
      const inbound = new Set<string>();
      (await peer.getStats()).forEach((row: RTCInboundRtpStreamStats) => {
        if (row.type === 'inbound-rtp' && row.kind === 'audio' && (row.totalAudioEnergy ?? 0) > 0) {
          inbound.add(row.trackIdentifier);
        }
      });
      for (const { track } of peer.getReceivers()) {
        if (track.readyState === 'live' && inbound.has(track.id)) tracks.push(track);
      }
    }
    const mics = w.microphones!;
    if (tracks.length !== 10 || mics.length !== 9 || !mics.every(id => tracks.some(t => t.id === id))) {
      throw new Error('Expected nine pinned microphones and one display track, received ' + tracks.length);
    }
    const context = new AudioContext();
    try {
      await context.audioWorklet.addModule(url);
      await context.resume();
      const meter = new AudioWorkletNode(context, 'voice-gaps', { numberOfInputs: 11 });
      meter.connect(context.destination); // Processor outputs silence.
      for (const track of tracks) {
        const index = mics.indexOf(track.id);
        context.createMediaStreamSource(new MediaStream([track])).connect(meter, 0, index < 0 ? 9 : index);
      }
      type Reading = { gaps: number[]; elapsed: number };
      const read = (command: 'read' | 'reset') => new Promise<Reading>((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('Audio meter stalled')), 2000);
        meter.port.onmessage = (event: MessageEvent<Reading>) => {
          clearTimeout(timer);
          resolve(event.data);
        };
        meter.port.postMessage(command);
      });
      // A separate reference never enters the call. Silence it for 200 ms
      // to check the meter and audio clock before recording actual gaps.
      const tone = context.createOscillator();
      const gain = context.createGain();
      tone.connect(gain).connect(meter, 0, 10);
      tone.start();
      await new Promise(resolve => setTimeout(resolve, 300));
      await read('reset');
      const start = context.currentTime + 0.1;
      gain.gain.setValueAtTime(0, start);
      gain.gain.setValueAtTime(1, start + 0.2);
      await new Promise(resolve => setTimeout(resolve, 500));
      const calibration = (await read('reset')).gaps[10]!;
      if (Math.abs(calibration - 200) > 6) throw new Error('Invalid gap calibration ' + calibration);
      return { calibration, close: () => context.close(), sample: () => read('read') };
    } catch (error) {
      await context.close();
      throw error;
    }
  }, moduleUrl);
}

export async function exerciseLink(viewer: Page, link: Link, text: Locator, motion: Locator,
  textPresenter: Page, motionPresenter: Page, windows: 1 | 5) {
  const meter = process.env.CLARITY_VOICE_GAPS === '1' ? await monitorGaps(viewer) : undefined;
  const traces: Awaited<ReturnType<typeof traceScreen>>[] = [];
  try {
    if (meter) console.log('Reference silence ms', await meter.evaluate(m => m.calibration));
    traces.push(await traceScreen(text, 'text'));
    traces.push(await traceScreen(motion, 'motion'));
    await measureLink(viewer, link, text, motion, textPresenter, motionPresenter, windows, traces, meter);
  } finally {
    for (const trace of traces) {
      await trace.evaluate(t => t.stop()).catch(() => {});
      await trace.dispose();
    }
    if (meter) {
      // Navigation or a closed page already destroyed the context. Avoid
      // replacing a measurement failure with a stale handle error.
      await meter.evaluate(m => m.close()).catch(() => {});
      await meter.dispose();
    }
  }
}

// The receiver's freeze counter updates only when playback resumes.
// Use compositor timestamps to locate gaps relative to rendered quality
// changes, on one browser clock. Keep participant IDs out of the trace.
async function traceScreen(locator: Locator, profile: 'text' | 'motion') {
  return locator.evaluateHandle((video: HTMLVideoElement, profile) => {
    const panel = video.closest('figure')?.querySelector('.watched-screen__tools');
    if (!panel?.querySelector('button[aria-label="Picture quality"]')) throw new Error('Missing screen controls');
    const events: object[] = [];
    let previous: VideoFrameCallbackMetadata | undefined;
    let quality: string | undefined;
    const observe = () => {
      const note = panel.querySelector('.watched-screen__note')?.textContent;
      const next = note === 'Smaller, so voices stay clear' ? 'speech' : note === 'Smaller, because video got lost' ? 'video' : 'auto';
      if (next !== quality) events.push({ at: Math.round(performance.now()), quality: next });
      quality = next;
    };
    const observer = new MutationObserver(observe);
    observer.observe(panel, { subtree: true, childList: true, characterData: true });
    observe();
    const frame: VideoFrameRequestCallback = (_, current) => {
      const at = Math.round(current.presentationTime);
      if (previous && current.presentationTime - previous.presentationTime >= 300) {
        events.push({ from: Math.round(previous.presentationTime), at,
          skippedCallbacks: current.presentedFrames - previous.presentedFrames - 1 });
      }
      if (current.width !== previous?.width) events.push({ at, width: current.width });
      previous = current;
      ticket = video.requestVideoFrameCallback(frame);
    };
    let ticket = video.requestVideoFrameCallback(frame);
    return {
      read() {
        if (!video.isConnected || !previous) throw new Error('Screen trace lost its video');
        const now = performance.now();
        return { profile, at: Math.round(now), frameAgeMs: Math.floor(now - previous.presentationTime),
          events: events.splice(0) };
      },
      stop() {
        video.cancelVideoFrameCallback(ticket);
        observer.disconnect();
      },
    };
  }, profile);
}

async function measureLink(viewer: Page, link: Link, text: Locator, motion: Locator,
  textPresenter: Page, motionPresenter: Page, windows: 1 | 5,
  traces: Awaited<ReturnType<typeof traceScreen>>[], meter?: Awaited<ReturnType<typeof monitorGaps>>) {
  const video = (locator: Locator) => locator.evaluate((v: HTMLVideoElement) => {
    const { totalVideoFrames, droppedVideoFrames } = v.getVideoPlaybackQuality();
    return { width: v.videoWidth, height: v.videoHeight, frames: totalVideoFrames - droppedVideoFrames };
  });
  const snapshot = async () => {
    const [receiver, textVideo, motionVideo, sender, motionSender] = await Promise.all([
      sample(link, motion), video(text), video(motion), videoLayers(textPresenter), videoLayers(motionPresenter),
    ]);
    for (const publisher of [sender, motionSender]) {
      expect(publisher.layers).toHaveLength(2);
      expect(new Set(publisher.layers.map(layer => layer.cap)).size).toBe(2);
      for (const layer of publisher.layers) expect(layer.frames).toBeDefined();
    }
    return { ...receiver, traffic: link.motionTraffic(receiver.ssrc),
      text: textVideo, motion: motionVideo, sender, motionSender };
  };
  let previous = await snapshot();
  const interval = async () => {
    const start = performance.now();
    const samples = [];
    for (const offset of [500, 1000, 1500]) {
      await viewer.waitForTimeout(Math.max(0, start + offset - performance.now()));
      samples.push(await readPattern(motion));
    }
    await viewer.waitForTimeout(Math.max(0, start + 2000 - performance.now()));
    const [next, last] = await Promise.all([snapshot(), readPattern(motion)]);
    samples.push(last);
    const elapsed = next.time - previous.time;
    const kbps = Math.round((next.delivered - previous.delivered) * 8 / elapsed);
    const difference = (row: typeof next.audio[number], old: typeof next.audio[number]) => {
      if (row.bytes < old.bytes) throw new Error('Audio byte counter reset');
      return { bytes: row.bytes - old.bytes, energy: row.energy - old.energy, samples: row.samples - old.samples,
        concealed: row.concealed - old.concealed, lost: Math.max(0, row.lost - old.lost), jitter: row.jitter };
    };
    const delta = next.audio.map((row, i) => difference(row, previous.audio[i]!));
    if (!next.shared || !previous.shared) throw new Error('Expected one shared audio track');
    const sound = difference(next.shared, previous.shared);
    const soundQuality = worstConcealment([sound]);
    const emitted = next.emitted - previous.emitted;
    const concealment = worstConcealment(delta);
    const gaps = meter && gapReading(await meter.evaluate(m => m.sample()));
    const point = {
      timeline: await Promise.all(traces.map(trace => trace.evaluate(t => t.read()))),
      ...gaps,
      kbps, dropped: next.dropped - previous.dropped,
      active: delta.filter(row => row.energy > 0 && row.samples > 0).length,
      lost: delta.reduce((n, row) => n + row.lost, 0),
      maxJitterMs: Math.round(1000 * Math.max(...delta.map(row => row.jitter))),
      maxConcealPct: concealment.percent,
      microphoneKbps: Math.round(delta.reduce((sum, mic) => sum + mic.bytes, 0) * 8 / elapsed),
      sharedAudioKbps: Math.round(sound.bytes * 8 / elapsed),
      sharedConcealPct: soundQuality.percent,
      limited: await viewer.getByText(/^Smaller, (?:so voices stay clear|because video got lost)$/).count(),
      speech: await viewer.getByText('Smaller, so voices stay clear', { exact: true }).count(),
      text: next.text.width, motion: next.motion.width,
      textHeight: next.text.height, motionHeight: next.motion.height,
      textFps: Math.round((next.text.frames - previous.text.frames) * 1000 / elapsed),
      sender: layerRates(next.sender, previous.sender, elapsed),
      motionSender: layerRates(next.motionSender, previous.motionSender, elapsed),
      moving: movingDetail(samples),
      pattern: samples.map(s => s && [s.left, Math.round(s.contrast * 100)]),
      motionBufferMs: emitted > 0 ? Math.round(1000 * (next.delay - previous.delay) / emitted) : null,
      textFrames: next.text.frames - previous.text.frames,
      motionFps: Math.round((next.motion.frames - previous.motion.frames) * 1000 / elapsed),
      motionProxy: {
        arrivals: next.traffic.arrivals - previous.traffic.arrivals,
        markers: next.traffic.markers - previous.traffic.markers,
        drops: next.traffic.drops - previous.traffic.drops,
        sent: next.traffic.sent - previous.traffic.sent,
        sentMarkers: next.traffic.sentMarkers - previous.traffic.sentMarkers,
      },
      motionReceived: next.received - previous.received, motionLost: next.lost - previous.lost,
      motionFramesReceived: next.frames - previous.frames, motionFramesDropped: next.discarded - previous.discarded,
      motionNacks: next.nacks - previous.nacks,
      motionRetransmissions: next.retries === undefined || previous.retries === undefined
        ? null : next.retries - previous.retries,
      motionDecoded: next.decoded - previous.decoded, motionKeys: next.keys - previous.keys,
      motionPli: next.pli - previous.pli, motionFreezeMs: Math.round(1000 * (next.frozen - previous.frozen)),
      fidelity: Math.round(await glyphFidelity(text) * 1000) / 1000,
    };
    previous = next;
    console.log('viewer link', JSON.stringify(point));
    // Fail the run on incomplete coverage but retain subsequent video
    // evidence. Never substitute zero for an unmeasured audio gap.
    if (gaps) expect.soft(gaps.micGapMs, 'Interrupted audio meter').not.toBeNull();
    expect(point.active).toBe(9);
    expect.soft(sound.energy, 'Shared audio must advance').toBeGreaterThan(0);
    expect.soft(soundQuality.excessive, 'At least 10% concealed shared audio samples').toBe(false);
    expect.soft(concealment.excessive, 'At least 10% concealed samples on a microphone').toBe(false);
    return point;
  };

  const baseline = await interval();
  expect(baseline.kbps).toBeGreaterThan(1200);
  expect(baseline.moving).toBe(true);
  expect(baseline.motionProxy.sentMarkers, 'Motion stream must traverse the proxy').toBeGreaterThan(0);
  link.limit(1200);
  const limited = [];
  for (let i = 0; i < 6 * windows; i++) limited.push(await interval());
  link.limit(0);
  const start = performance.now();
  // Keep collecting recovery evidence even when the capped phase fails.
  expect.soft(limited.some(p => p.dropped > 0)).toBe(true);
  expect.soft(limited.some(p => p.limited > 0)).toBe(true);
  expect.soft(limited.every(p => p.kbps <= 1260)).toBe(true);
  expect.soft(limited.every(p => p.text === 1920 && p.textHeight === 1080 && p.fidelity > 0.8)).toBe(true);
  for (let i = 0; i < windows; i++) {
    const samples = limited.slice(i * 6, (i + 1) * 6);
    const summary = cappedPlayback(samples);
    console.log('Capped viewer window', i + 1, JSON.stringify(summary));
    expect.soft(summary.passing, 'Capped playback in window ' + (i + 1)).toBeGreaterThanOrEqual(2);
  }
  if (windows > 1) console.log('Capped viewer total', JSON.stringify(cappedPlayback(limited)));
  let consecutive = 0;
  while (performance.now() - start < 60_000) {
    const p = await interval();
    const elapsed = performance.now() - start;
    consecutive = fullPlayback(p) ? consecutive + 1 : 0;
    if (consecutive === 2 && elapsed <= 60_000) {
      console.log('Both screens sustained full resolution and frame rate after', Math.round(elapsed), 'ms');
      expect(elapsed, 'Sustained screen recovery after lifting the cap').toBeLessThanOrEqual(15_000);
      return;
    }
  }
  throw new Error('Automatic screen quality did not recover within one minute');
}
