/** Loud enough to hear, for turning sound back on after the volume was slid down to nothing. */
const AUDIBLE = 50;
const BARELY = 10;

/**
 * How loud the shared sound plays here.
 *
 *   on      --toggle-->      muted
 *   muted   --toggle-->      on at its volume, or an audible one
 *   blocked --toggle-->      on       (the press is what the browser was waiting for)
 *   any     --volume(v)-->   on at v, or muted when v is 0
 *   on      --blocked-->     blocked  (the browser plays nothing aloud before a press)
 *
 * `blocked` is the browser's doing, not a choice, so it is shown as an offer and never saved.
 * No terminal state.
 */
export interface ViewerSound {
  kind: 'on' | 'muted' | 'blocked';
  /** 1 to 100: where it plays, or would. */
  volume: number;
}

export type ViewerSoundEvent = { kind: 'toggle' | 'blocked' } | { kind: 'volume'; volume: number };

/** The saved choice, as the state it starts in. */
export function savedSound({ viewerMuted, viewerVolume }: { viewerMuted: boolean; viewerVolume: number }): ViewerSound {
  return { kind: viewerMuted || viewerVolume === 0 ? 'muted' : 'on', volume: viewerVolume || AUDIBLE };
}

export function viewerSoundTransition(sound: ViewerSound, event: ViewerSoundEvent): ViewerSound {
  switch (event.kind) {
    case 'toggle':
      if (sound.kind === 'on') return { ...sound, kind: 'muted' };
      return { kind: 'on', volume: sound.volume < BARELY ? AUDIBLE : sound.volume };
    case 'volume':
      return event.volume > 0
        ? { kind: 'on', volume: event.volume }
        : { ...sound, kind: 'muted' };
    case 'blocked':
      return sound.kind === 'on' ? { ...sound, kind: 'blocked' } : sound;
  }
}
