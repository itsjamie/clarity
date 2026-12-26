/**
 * Whether the screen that you share shows this page. A preview would then hold a
 * smaller picture of itself, which holds a smaller one, and so on.
 *
 * The browser does not say which window was chosen, or on which of several
 * displays it is. So the place of the preview blinks for a second, too dark to
 * notice, and the shared picture is searched for that.
 *
 * - `looking`: the search goes on, and there is no preview yet.
 * - `mirror`: the page is in the picture, so the preview stays away.
 * - `clear`: it is not, so the picture can be shown.
 *
 * `at` is the display that this window stands on. `found` counts only for the
 * display it was looked for on. `moved` starts over, unless the answer for that
 * display is known. No state is terminal. Another source has its own machine.
 */
export interface Mirror { kind: 'looking' | 'mirror' | 'clear'; at: string }

export type MirrorEvent =
  | { kind: 'found'; at: string; mirror: boolean }
  | { kind: 'moved'; at: string; known: boolean | undefined };

export function mirrorTransition(state: Mirror, event: MirrorEvent): Mirror {
  if (event.kind === 'found') return state.kind === 'looking' && state.at === event.at ? answer(event.at, event.mirror) : state;
  return event.at === state.at ? state : answer(event.at, event.known);
}

export function answer(at: string, mirror: boolean | undefined): Mirror {
  return { kind: mirror === undefined ? 'looking' : mirror ? 'mirror' : 'clear', at };
}

/** When the place of the preview is lit, step by step. */
export const code = [true, false, true, true, false, true] as const;
/** The picture is looked at so often in each step. */
export const looks = 2;
/** A picture can be late by so many looks. */
export const late = 3;
/** So many points must blink like the code. Even a small preview has more. */
const enough = 6;

/** Whether some place in the picture blinks like the code. Every frame has the
 * brightness of the same points, one look after the other. */
export function holdsPage(frames: readonly Uint8Array[]): boolean {
  for (let delay = 0; delay <= late; delay += 1) {
    const steps = code.map((lit, step) => ({ lit, points: frames[looks * (step + 1) - 1 + delay] }));
    let found = 0;
    for (let point = 0; point < (frames[0]?.length ?? 0); point += 1) {
      if (steps.every(({ lit, points }) => {
        const light = points?.[point] ?? 255;
        return lit ? light >= 16 && light <= 48 : light <= 10;
      })) found += 1;
    }
    if (found >= enough) return true;
  }
  return false;
}
