import type { CSSProperties, ReactNode } from 'react';
import { IconButton } from '@/components/ui/button';
import { Slider } from '@/components/ui/slider';
import { useLasting } from '@/hooks/use-lasting';
import { useGroupsSession } from '../../session/groups-context';
import { lengthOf, playTime } from '../../session/media-words';
import type { Clip } from '../../session/player-machine';
import { Moving } from './moving';
import { useTabStop } from './tab-stop';
import { usePlayer } from './use-player';
import { VoiceBars } from './voice-bars';

/** How far an arrow key goes, in seconds. */
const STEP = 5;
/** For a voice message that says nothing about itself. */
const silence = Array<number>(64).fill(0);

interface VoiceControlsProps {
  clip: Clip;
  waveform?: readonly number[];
  /** What else there is to do, beside the time. */
  children?: ReactNode;
}

/** Plays a voice message: play or pause, its bars as the place to seek, and the
 * time. */
export function VoiceControls({ clip, waveform = silence, children }: VoiceControlsProps) {
  const { player } = useGroupsSession();
  const { id, milliseconds } = clip;
  const state = usePlayer(id);
  const tabIndex = useTabStop();
  // Mostly the file is here at once.
  const waiting = useLasting(state.kind === 'loading', 500);
  const on = state.kind === 'playing' || state.kind === 'loading';
  const at = 'at' in state ? state.at : 0;
  const foreign = state.kind === 'foreign';
  const length = lengthOf(milliseconds);
  return <div className="voice">
    <IconButton icon={on ? 'pause' : 'play'} label={on ? 'Pause' : 'Play'} variant="neutral" className="voice__play" tabIndex={tabIndex}
      disabled={foreign} aria-busy={waiting || undefined} onClick={() => player.press(clip)} />
    <div className="voice__seek" style={{ '--bars': waveform.length, '--played': at / milliseconds } as CSSProperties}>
      <VoiceBars levels={waveform} />
      {/* The same ones once more, bright, as far as it was played. */}
      <VoiceBars levels={waveform} />
      <Slider label="Position" hideLabel value={at / 1_000} max={milliseconds / 1_000} step={0.1} keyStep={STEP} tabIndex={tabIndex} disabled={foreign}
        format={seconds => playTime(seconds) + ' of ' + length} onChange={seconds => player.seek(clip, seconds * 1_000)} />
    </div>
    <div className="voice__about">
      <span className="voice__time">{waiting ? <Moving id={id} word="Loading" />
        : on || at ? <>{playTime(at / 1_000)}<span className="voice__of"> / {length}</span></> : length}</span>
      {children}
    </div>
  </div>;
}
