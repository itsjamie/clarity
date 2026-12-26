/**
 * What the video element shows of the stream it was given.
 *
 *   any     --given(stream)-->    waiting   (another stream, or none while nothing is shared)
 *   waiting --refused(stream)-->  held      (this browser plays nothing before a tap)
 *   held    --started(stream)-->  waiting
 *   any     --frame(stream)-->    showing   (or its new size)
 *
 * Invariant: only a frame of the stream it holds makes a picture. A stream that arrives before its
 * first frame is not one, and neither is what a paused share left on the screen. Events that name
 * another stream are late and change nothing. No terminal state.
 */
export type Picture =
  | { kind: 'waiting'; stream: MediaStream | null }
  | { kind: 'held'; stream: MediaStream }
  | { kind: 'showing'; stream: MediaStream; width: number; height: number };

export type PictureEvent =
  | { kind: 'given'; stream: MediaStream | null }
  | { kind: 'refused' | 'started'; stream: MediaStream }
  | { kind: 'frame'; stream: MediaStream; width: number; height: number };

export const NO_PICTURE: Picture = { kind: 'waiting', stream: null };

export function pictureTransition(picture: Picture, event: PictureEvent): Picture {
  if (event.kind === 'given') {
    return picture.kind === 'waiting' && picture.stream === event.stream
      ? picture
      : { kind: 'waiting', stream: event.stream };
  }
  const { stream } = event;
  if (picture.stream !== stream) return picture;
  switch (event.kind) {
    case 'refused':
      return picture.kind === 'waiting' ? { kind: 'held', stream } : picture;
    case 'started':
      return picture.kind === 'held' ? { kind: 'waiting', stream } : picture;
    case 'frame': {
      const { width, height } = event;
      if (!(width > 0 && height > 0)) return picture;
      return picture.kind === 'showing' && picture.width === width && picture.height === height
        ? picture
        : { kind: 'showing', stream, width, height };
    }
  }
}
