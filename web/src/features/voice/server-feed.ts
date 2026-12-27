import { ParticipantEvent, type LocalTrack, type LocalTrackPublication, type Room, type TrackPublishOptions } from 'livekit-client';
import type { ScreenUpload } from '@/generated/protocol';

// A sender can still send bandwidth probes from its packet history after
// replaceTrack(null). Stop the encodings too. Queue the replacement now,
// then serialize parameter changes so a fast Watch/Stop leaves them off.
const changes = new WeakMap<RTCRtpSender, Promise<void>>();

export function sendScreenTrack(sender: RTCRtpSender, track: MediaStreamTrack | null) {
  const previous = changes.get(sender);
  const replacement = sender.replaceTrack(track);
  const change: Promise<void> = Promise.all([previous?.catch(() => {}), replacement]).then(async () => {
    if (changes.get(sender) !== change) return;
    const parameters = sender.getParameters();
    const active = track !== null;
    if (parameters.encodings.every(layer => layer.active === active)) return;
    for (const layer of parameters.encodings) layer.active = active;
    await sender.setParameters(parameters);
  });
  changes.set(sender, change);
  return change;
}

/** The SDK attaches a new source during replacement. Disable the sender
 * first, then let the owner reapply the latest watch after the swap. */
export async function replaceScreenTrack(track: LocalTrack, next: MediaStreamTrack) {
  if (track.sender) await sendScreenTrack(track.sender, null);
  await track.replaceTrack(next, true);
}

type Feed = {
  original: MediaStreamTrack;
  clone: MediaStreamTrack;
  screen?: Exclude<ScreenUpload, { kind: 'off' }>;
  sender?: RTCRtpSender;
  publication?: LocalTrackPublication;
};

/** Observe the sender before negotiation so an idle publication can be
 * detached before even its first frame leaves the device. */
export async function publishScreenTrack(room: Room, track: MediaStreamTrack, options: TrackPublishOptions,
  created: (sender: RTCRtpSender) => void) {
  const local = room.localParticipant;
  const reserve = (sender: RTCRtpSender) => {
    if (sender.track === track) created(sender);
  };
  local.on(ParticipantEvent.LocalSenderCreated, reserve);
  try {
    return await local.publishTrack(track, options);
  } finally {
    local.off(ParticipantEvent.LocalSenderCreated, reserve);
  }
}

/** One server upload per source regardless of subscriber count. Revocation
 * stops the clone synchronously, even when publishTrack is still pending.
 * The original capture stays live for the local preview. */
export class ServerFeed {
  readonly #room: Room;
  readonly #fail: () => void;
  #current?: Feed;
  #queue = Promise.resolve();

  constructor(room: Room, fail: () => void) {
    this.#room = room;
    this.#fail = fail;
  }

  set(original?: MediaStreamTrack, options?: TrackPublishOptions, screen?: ScreenUpload) {
    if (screen?.kind === 'off') {
      original = undefined;
      screen = undefined;
    }
    const previous = this.#current;
    if (previous?.original === original && previous?.screen?.id === screen?.id) {
      if (previous && screen) {
        const before = previous.screen;
        if (before?.kind === screen.kind &&
            (before.kind !== 'announced' || screen.kind !== 'announced' || before.paused === screen.paused)) return;
        previous.screen = screen;
        this.#align(previous);
      }
      return;
    }
    previous?.clone.stop();
    const next: Feed | undefined = original ? { original, clone: original.clone(), screen } : undefined;
    this.#current = next;
    const local = this.#room.localParticipant;
    this.#queue = this.#queue.then(async () => {
      // An older viewer watches the LiveKit SID. Replacing the publication
      // itself would discard their selection on every change of window.
      const publication = previous?.publication;
      if (next?.screen && this.#current === next && previous?.screen?.id === next.screen.id &&
        publication?.videoTrack) {
        const track = publication.videoTrack;
        track.publishOptions = { ...options, simulcast: track.publishOptions?.simulcast };
        track.lastEncodedDimensions = undefined;
        await replaceScreenTrack(track, next.clone);
        if (options?.degradationPreference) await track.setDegradationPreference(options.degradationPreference);
        next.publication = publication;
        next.sender = track.sender;
        this.#align(next);
        return;
      }
      if (previous) await local.unpublishTrack(previous.clone, false);
      if (!next || this.#current !== next) return;
      if (!next.screen) {
        await local.publishTrack(next.clone, options);
        return;
      }
      // LiveKit discovers a single encoding from SDP. Multiple simulcast
      // RIDs require a media packet before a viewer can see the track.
      const video = { ...options, name: options?.name ?? 'clarity-screen-' + next.screen.id,
        simulcast: next.screen.kind === 'announced' ? false : options?.simulcast };
      next.publication = await publishScreenTrack(this.#room, next.clone, video, sender => {
        next.sender = sender;
        if (next.screen?.kind === 'announced') this.#align(next);
      });
      next.sender ??= next.publication.videoTrack?.sender;
      this.#align(next);
    }).catch(() => {
      if (next) this.#failed(next);
    });
  }

  #failed(feed: Feed) {
    if (this.#current !== feed) return;
    feed.clone.stop();
    this.#fail();
  }

  #align(feed: Feed) {
    if (this.#current !== feed || !feed.screen) return;
    const { screen, sender, publication } = feed;
    const failed = () => {
      if (feed.screen === screen) this.#failed(feed);
    };
    if (sender) {
      const track = screen.kind === 'sending' ? feed.clone : null;
      // Leave the encodings alone until they are negotiated.
      void (publication ? sendScreenTrack(sender, track) : sender.replaceTrack(track)).catch(failed);
    }
    const paused = screen.kind === 'announced' && screen.paused;
    if (publication) {
      void (paused ? publication.mute() : publication.unmute()).catch(failed);
    }
  }
}
