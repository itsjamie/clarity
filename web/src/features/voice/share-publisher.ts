import { Track, VideoPreset, type LocalTrackPublication, type Room } from 'livekit-client';
import { transition, type ShareState } from './share-publisher-machine';

export type ShareSnapshot = { kind: Exclude<ShareState['kind'], 'disposed'>; error?: string };
type Capture = { ticket: symbol; stream: MediaStream; publications: LocalTrackPublication[] };

export class SharePublisher {
  readonly #room: Room;
  readonly #changed: () => void;
  #state: ShareState = { kind: 'idle' };
  #capture?: Capture;
  // Serialize SFU mutations, never the picker or stopping browser capture.
  #queue = Promise.resolve();

  constructor(room: Room, changed: () => void) {
    this.#room = room;
    this.#changed = changed;
  }

  get snapshot(): ShareSnapshot {
    const state = this.#state;
    return {
      kind: state.kind === 'disposed' ? 'idle' : state.kind,
      error: 'error' in state ? state.error : undefined,
    };
  }

  #send(event: Parameters<typeof transition>[1]) {
    const next = transition(this.#state, event);
    if (next === this.#state) return false;
    this.#state = next;
    const capture = this.#capture;
    if (capture && (!('ticket' in next) || next.ticket !== capture.ticket)) {
      this.#capture = undefined;
      capture.stream.getTracks().forEach(track => track.stop());
      this.#queue = this.#queue.then(async () => {
        for (const publication of capture.publications) {
          if (publication.track) await this.#room.localParticipant.unpublishTrack(publication.track).catch(() => {});
        }
      });
    }
    if (next.kind !== 'disposed') this.#changed();
    return true;
  }

  stop() { this.#send({ kind: 'stop' }); }
  dispose() { this.#send({ kind: 'dispose' }); }

  pause(paused: boolean) {
    const capture = this.#capture;
    if (!capture || !this.#send({ kind: paused ? 'pause' : 'resume' })) return;
    if (paused) capture.stream.getTracks().forEach(track => { track.enabled = false; });
    for (const publication of capture.publications) {
      void (paused ? publication.mute() : publication.unmute()).catch(() => {
        this.#send({ kind: 'failed', ticket: capture.ticket, error: 'Screen sharing was interrupted.' });
      });
    }
  }

  async start(profile: 'text' | 'motion', audio: boolean) {
    const ticket = Symbol();
    if (!this.#send({ kind: 'start', ticket })) return;
    const fps = profile === 'motion' ? 60 : 30;
    let timeout: ReturnType<typeof setTimeout> | undefined;
    try {
      const options = {
        video: { frameRate: { ideal: fps }, width: { ideal: 1920 }, height: { ideal: 1080 } },
        audio: audio && { suppressLocalAudioPlayback: false, restrictOwnAudio: true },
        windowAudio: audio ? 'window' : 'exclude',
        selfBrowserSurface: 'exclude', systemAudio: 'exclude', surfaceSwitching: 'include',
      };
      const stream = await navigator.mediaDevices.getDisplayMedia(options as DisplayMediaStreamOptions);
      const video = stream.getVideoTracks()[0];
      this.#send({ kind: 'selected', ticket });
      if (this.#state.kind !== 'requesting' || this.#state.ticket !== ticket || !video || video.readyState === 'ended') {
        stream.getTracks().forEach(track => track.stop());
        this.#send({ kind: 'failed', ticket, error: 'Screen capture unavailable.' });
        return;
      }
      // People can take as long as they like in the browser's picker.
      timeout = setTimeout(() => {
        this.#send({ kind: 'failed', ticket, error: 'Screen sharing timed out.' });
      }, 60_000);
      const capture: Capture = { stream, ticket, publications: [] };
      this.#capture = capture;
      video.addEventListener('ended', () => this.#send({ kind: 'ended', ticket }), { once: true });
      const sound = audio ? stream.getAudioTracks()[0] : undefined;
      for (const track of stream.getTracks()) {
        if (track !== video && track !== sound) track.stop();
      }
      this.#queue = this.#queue.then(async () => {
        if (this.#capture !== capture) return;
        const participant = this.#room.localParticipant;
        const { width = 0, height = 0 } = video.getSettings();
        const hd = Math.min(width, height) >= 720;
        // Chromium can stall the high HD Text encoder at startup with
        // text/detail hints. Keep resolution via degradationPreference.
        video.contentHint = hd ? 'motion' : profile;
        if (!hd && profile === 'text' && video.contentHint !== 'text') video.contentHint = 'detail';
        capture.publications.push(await participant.publishTrack(video, {
          source: Track.Source.ScreenShare, simulcast: true, videoCodec: 'vp8', backupCodec: false,
          screenShareEncoding: { priority: 'low', maxBitrate: fps === 60 ? 6_000_000 : 4_000_000, maxFramerate: fps },
          // Budget both fallbacks together. Text retains glyphs at 5 fps.
          // Motion gives up half of each axis for more frequent updates.
          screenShareSimulcastLayers: !hd ? undefined : [
            profile === 'text'
              ? new VideoPreset(1920, 1080, 225_000, 5, 'low')
              : new VideoPreset(Math.floor(width / 2), Math.floor(height / 2), 200_000, 24, 'low'),
          ],
          degradationPreference: profile === 'text' ? 'maintain-resolution' : 'maintain-framerate',
        }));
        if (this.#capture !== capture) return;
        if (sound) {
          capture.publications.push(await participant.publishTrack(sound, { source: Track.Source.ScreenShareAudio }));
        }
        this.#send({
          kind: 'published', ticket,
          error: audio && !sound ? 'The selected source did not provide shared audio.' : undefined,
        });
      }).catch(() => {
        this.#send({ kind: 'failed', ticket, error: 'Could not publish this screen.' });
      });
      await this.#queue;
    } catch {
      this.#send({ kind: 'failed', ticket, error: 'Screen capture cancelled or unavailable.' });
    } finally {
      clearTimeout(timeout);
    }
  }
}
