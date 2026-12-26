/** What the place of a GIF needs at the moment: nothing far from the screen,
 * its picture close to it, or motion. */
export type Want = 'nothing' | 'picture' | 'motion';

/** Someone sees it, in the window in front, and nobody stopped it. */
export function wantOf({ sight, front, plays }: { sight: 'far' | 'near' | 'seen'; front: boolean; plays: boolean }): Want {
  return sight === 'far' ? 'nothing' : sight === 'seen' && front && plays ? 'motion' : 'picture';
}

/** What an image loads: the GIF itself, or the small picture that the server
 * may have of it. The pass is the one that it is asked for with. */
export interface Source { of: 'gif' | 'still'; pass: string }

/** What the machine goes by at an event. */
export interface Circumstances {
  want: Want;
  /** The pass of the server now. */
  pass: string;
  /** What to show while nothing moves. */
  stands: Source['of'];
  /** Loads no whole GIF that nobody asked for. */
  saving: boolean;
}

/**
 * The picture of one GIF. An image cannot be stopped, so a GIF that stands is
 * its first picture, drawn once, and has no image anymore.
 * - `resting` has nothing to show and loads nothing.
 * - `loading` waits for an image. A drawing from before stays until then.
 * - `arriving` had nothing to show either, so its image is on screen while it
 *   loads.
 * - `moving` has the whole image on screen. Only these two take time to draw.
 * - `standing` has the drawing. It is empty when there is no small picture and
 *   the browser saves data.
 * - `failed` asks after a while whether the GIF is there now, a few times and
 *   longer apart each time. Then only someone who presses, another pass or a
 *   look elsewhere helps. While nobody answers it goes on, because that costs
 *   the provider nothing.
 * `changed` follows what the place wants. An image reports with its source, and
 * one of another source changes nothing. An answer names the state that asked,
 * and counts only while that is still the current one. A pass is out of date
 * when the server has started again. What has loaded keeps its own, because the
 * browser has it under that address, and only what fails goes on with the new
 * one. No terminal state.
 */
export type GifState =
  | { kind: 'resting'; pass?: string }
  | { kind: 'loading' | 'arriving' | 'moving' | 'standing'; source: Source }
  | { kind: 'failed'; pass: string; asked: number };

export type GifEvent =
  | { kind: 'changed' | 'again' }
  | { kind: 'loaded' | 'failed'; source: Source }
  | { kind: 'answered'; to: GifState; answer: 'here' | 'gone' | 'refused' | 'away' };

export const resting: GifState = { kind: 'resting' };

/** How long `failed` waits before it asks. The server refuses too many pictures
 * for a minute. */
export const WAITS_MS: readonly number[] = [15_000, 30_000, 60_000];

export function gifTransition(state: GifState, event: GifEvent, now: Circumstances): GifState {
  const { want, pass, stands, saving } = now;
  const load = (pass: string, of = want === 'motion' ? 'gif' : stands, kind: 'loading' | 'arriving' = want === 'motion' ? 'arriving' : 'loading'): GifState =>
    want === 'nothing' ? { kind: 'resting' } : { kind, source: { of, pass } };
  switch (event.kind) {
    case 'changed': {
      if (state.kind === 'resting') return want === 'nothing' ? state : load(state.pass ?? pass);
      if (state.kind === 'failed') return want === 'nothing' ? resting : state.pass === pass ? state : load(pass);
      const { kind, source } = state;
      if (want === 'nothing') return { kind: 'resting', pass: source.pass };
      if (want === 'picture') return kind === 'moving' ? { kind: 'standing', source } : kind === 'arriving' ? { kind: 'loading', source } : state;
      if (kind === 'standing') return load(source.pass, 'gif', 'loading');
      return source.of === 'gif' ? state : load(source.pass);
    }
    case 'loaded':
      if ((state.kind !== 'loading' && state.kind !== 'arriving') || state.source !== event.source) return state;
      return { kind: want === 'motion' ? 'moving' : 'standing', source: state.source };
    case 'failed': {
      if ((state.kind !== 'loading' && state.kind !== 'arriving') || state.source !== event.source) return state;
      const { of, pass: used } = state.source;
      if (used !== pass) return load(pass, of, state.kind);
      if (of === 'gif') return { kind: 'failed', pass, asked: 0 };
      return saving ? { kind: 'standing', source: state.source } : load(pass, 'gif');
    }
    case 'again': return state.kind === 'failed' ? load(pass, 'gif') : state;
    case 'answered': {
      const { to, answer } = event;
      if (state !== to || state.kind !== 'failed') return state;
      if (answer === 'here') return load(pass, 'gif');
      return { ...state, asked: answer === 'gone' ? WAITS_MS.length : answer === 'refused' ? state.asked + 1 : state.asked };
    }
  }
}
