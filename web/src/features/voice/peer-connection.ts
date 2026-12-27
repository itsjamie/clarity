import { Track } from 'livekit-client';
import type { IceConfiguration, PeerLink, PeerRequest, PeerSignal } from '@/generated/protocol';
import { toRtcIceServers, updateIceServers } from '@/lib/webrtc/ice-servers';
import { SenderParameterController } from '@/lib/webrtc/sender-parameter-controller';
import { displayAudioSdp, negotiate, outbound, samplePressure, type Negotiation, type OutboundSample } from './peer-machine';
import type { PlaybackTrack } from './voice-playback';

export type SendTracks = {
  primary: MediaStreamTrack;
  sound?: MediaStreamTrack;
  bitrate?: number;
  fps?: number;
};

export type Received = { video?: MediaStreamTrack; audio?: PlaybackTrack };

const videoParameters = new SenderParameterController();

function videoEncoding(tracks: SendTracks, saving: boolean) {
  const motion = tracks.fps === 60;
  // Match the screen publisher's layers. HD text keeps its full resolution
  // at a lower frame rate, while a small capture uses the half-size layer.
  const { width = 0, height = 0 } = tracks.primary.getSettings();
  const scale = motion || Math.min(width, height) < 720 ? 2 : 1;
  return saving
    ? { maxBitrate: motion ? 200_000 : 225_000, maxFramerate: motion ? 24 : 5, scaleResolutionDownBy: scale }
    : { maxBitrate: tracks.bitrate ?? 4_000_000, maxFramerate: tracks.fps ?? 30, scaleResolutionDownBy: 1 };
}

/** The link ID belongs to this instance alone. A stopped or replaced link
 * can neither send a signal nor deliver a track into its successor. */
export class PeerConnection {
  readonly #pc: RTCPeerConnection;
  readonly #id: string;
  readonly #send: (message: PeerRequest) => void;
  readonly #video: boolean;
  readonly #sound: boolean;
  readonly #sending: boolean;
  #state: Negotiation;
  #queue = Promise.resolve();
  #timer?: ReturnType<typeof setTimeout>;
  #prior?: OutboundSample;
  #input?: SendTracks;
  #saving: boolean;
  readonly received: Received = {};

  constructor(id: string, link: PeerLink, ice: IceConfiguration | undefined, tracks: SendTracks | undefined,
    send: (request: PeerRequest) => void, changed: () => void) {
    this.#id = id;
    this.#send = send;
    this.#video = link.source.kind === 'screen';
    this.#sound = link.source.kind === 'screen' && link.source.sound;
    this.#sending = !!tracks;
    this.#state = { kind: tracks ? 'answer' : 'offer', candidates: [] };
    this.#input = tracks;
    this.#saving = link.saving;
    const pc = new RTCPeerConnection({ bundlePolicy: 'max-bundle', iceServers: ice ? toRtcIceServers(ice) : [] });
    this.#pc = pc;
    pc.onicecandidate = ({ candidate }) => {
      if (candidate?.candidate) this.#signal({ kind: 'candidate', line: candidate.sdpMLineIndex ?? 0, value: candidate.candidate });
    };
    pc.onconnectionstatechange = () => {
      if (this.#closed()) return;
      if (pc.connectionState === 'connected') clearTimeout(this.#timer);
      if (pc.connectionState === 'disconnected' || pc.connectionState === 'failed') this.#retry(4000);
      changed();
    };
    pc.ontrack = ({ track, transceiver, receiver }) => {
      if (this.#closed() || this.#sending) return;
      const index = pc.getTransceivers().indexOf(transceiver);
      if (index === 0 && track.kind === 'video' && this.#video) this.received.video = track;
      else if (track.kind === 'audio' && (index === 0 && !this.#video ||
          index === 1 && link.source.kind === 'screen' && link.source.sound)) {
        this.received.audio = { kind: Track.Kind.Audio, source: this.#video ? Track.Source.ScreenShareAudio : Track.Source.Microphone,
          mediaStreamTrack: track, receiver };
      } else return;
      changed();
    };
    this.#retry(15_000);
    if (tracks) {
      const encoding = this.#video ? videoEncoding(tracks, link.saving) : undefined;
      const transceiver = pc.addTransceiver(tracks.primary, {
        direction: 'sendonly', sendEncodings: [encoding ?? { maxBitrate: 32_000, priority: 'high' }],
      });
      if (this.#video) {
        // A native receiver supports VP8 and hardware AV1. Browser capture
        // is VP8, including at a later handoff to LiveKit.
        const codecs = RTCRtpSender.getCapabilities?.('video')?.codecs.filter(c =>
          ['video/vp8', 'video/rtx'].includes(c.mimeType.toLowerCase()));
        if (codecs?.some(c => c.mimeType.toLowerCase() === 'video/vp8')) transceiver.setCodecPreferences?.(codecs);
      }
      if (tracks.sound) pc.addTransceiver(tracks.sound, { direction: 'sendonly', sendEncodings: [{ maxBitrate: 96_000 }] });
      this.#enqueue(async () => {
        // Give the viewer control of resolution from the first frame. The
        // browser can otherwise scale down again during its bandwidth probe.
        if (encoding) await videoParameters.apply(transceiver.sender, encoding);
        const offer = await pc.createOffer();
        if (this.#sound && offer.sdp) offer.sdp = displayAudioSdp(offer.sdp, 'sprop-stereo');
        await pc.setLocalDescription(offer);
        if (offer.sdp) this.#signal({ kind: 'offer', sdp: offer.sdp });
      });
    }
  }

  #closed() { return this.#state.kind === 'closed'; }

  #retry(delay: number) {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      if (!this.#closed()) this.#send({ kind: 'retry', link: this.#id });
    }, delay);
  }

  #signal(signal: PeerSignal) {
    if (!this.#closed()) this.#send({ kind: 'signal', link: this.#id, signal });
  }

  #enqueue(task: () => Promise<void>) {
    this.#queue = this.#queue.then(() => { if (!this.#closed()) return task(); })
      .catch(() => { if (!this.#closed()) this.#retry(3000); });
  }

  receive(signal: PeerSignal) {
    this.#enqueue(async () => {
      const effect = negotiate(this.#state, signal);
      this.#state = effect.state;
      if (effect.description) {
        await this.#pc.setRemoteDescription(effect.description);
        if (effect.description.type === 'offer') {
          const answer = await this.#pc.createAnswer();
          if (this.#sound && answer.sdp) answer.sdp = displayAudioSdp(answer.sdp, 'stereo');
          await this.#pc.setLocalDescription(answer);
          if (answer.sdp) this.#signal({ kind: 'answer', sdp: answer.sdp });
        }
      }
      for (const ice of effect.candidates) {
        await this.#pc.addIceCandidate({ sdpMLineIndex: ice.line, candidate: ice.value }).catch(() => {});
      }
    });
  }

  update(tracks: SendTracks, saving: boolean) {
    const prior = this.#input;
    if (prior?.primary === tracks.primary && prior.sound === tracks.sound && this.#saving === saving) return;
    this.#saving = saving;
    this.#input = tracks;
    this.#enqueue(async () => {
      const [main, audio] = this.#pc.getSenders();
      if (!main) return;
      if (main.track !== tracks.primary) await main.replaceTrack(tracks.primary);
      if (audio && tracks.sound && audio.track !== tracks.sound) await audio.replaceTrack(tracks.sound);
      if (this.#video) await videoParameters.apply(main, videoEncoding(tracks, saving));
    });
  }

  async sample(feedback: boolean) {
    const report = await this.#pc.getStats().catch(() => undefined);
    if (!report || this.#closed()) return;
    if (feedback && this.#sending) {
      const { baseline, limited } = samplePressure(outbound(report, this.#video), this.#prior);
      this.#prior = baseline;
      if (limited !== undefined) this.#send({ kind: 'feedback', link: this.#id, limited });
    }
    return report;
  }

  refresh(ice: IceConfiguration) { return updateIceServers(this.#pc, ice); }
  get state() { return this.#pc.connectionState; }

  dispose() {
    this.#state = negotiate(this.#state, { kind: 'close' }).state;
    clearTimeout(this.#timer);
    this.#pc.close();
  }
}
