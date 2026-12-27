import type { Dispatch } from 'react';

import { BarButton } from '@/components/room/bar-button';
import { Button, IconButton } from '@/components/ui/button';
import { Popover } from '@/components/ui/popover';
import { Segmented } from '@/components/ui/segmented';
import { Slider } from '@/components/ui/slider';
import { touchFirst } from '@/hooks/use-media';

import { LARGEST, SMALLEST, type Framing, type FramingEvent } from './framing-machine';
import type { ViewerSound, ViewerSoundEvent } from './viewer-sound-machine';

const percent = (value: number) => `${value}%`;

interface PictureControlsProps {
  sound: ViewerSound;
  onSound: (event: ViewerSoundEvent) => void;
  framing: Framing;
  onFraming: Dispatch<FramingEvent>;
  pointing: boolean;
  onPointing: (pointing: boolean) => void;
}

/** What a viewer can do with the picture. There are none of these without one. */
export function PictureControls({ sound, onSound, framing, onFraming, pointing, onPointing }: PictureControlsProps) {
  const touch = touchFirst();
  return (
    <>
      <SoundControl sound={sound} onSound={onSound} />
      <Popover
        label="Picture size"
        width={344}
        className="viewer-fit"
        trigger={(props) => <BarButton {...props} icon="fit" label="Picture size" value={sizeName(framing)} />}
      >
        <Segmented
          full
          label="Picture size"
          value={framing.kind}
          options={SIZES}
          onChange={(mode) => onFraming({ kind: 'chosen', mode })}
        />
        {framing.kind === 'actual' && (
          <Slider
            label="Zoom"
            min={SMALLEST * 100}
            max={LARGEST * 100}
            step={25}
            value={framing.zoom * 100}
            format={percent}
            onChange={(zoom) => onFraming({ kind: 'zoomed', zoom: zoom / 100 })}
          />
        )}
        <p className="room-note">
          {pointing ? 'Pointer is on. Choose a size here, or turn off Pointer to interact with the picture.'
            : (touch ? TOUCH_HINTS : HINTS)[framing.kind]}
        </p>
      </Popover>
      <BarButton
        icon="pointer"
        label="Pointer"
        note={touch ? 'Tap or draw to show something to everyone.' : 'Click or draw to show something to everyone. Holding Shift does the same.'}
        pressed={pointing}
        onClick={() => onPointing(!pointing)}
      />
    </>
  );
}

const SIZES = [
  { value: 'fit', label: 'Fit' },
  { value: 'fill', label: 'Fill' },
  { value: 'actual', label: 'Actual size' },
] as const;

function sizeName(framing: Framing): string {
  if (framing.kind === 'actual' && framing.zoom !== 1) return percent(framing.zoom * 100);
  return SIZES.find(({ value }) => value === framing.kind)!.label;
}

const HINTS: Record<Framing['kind'], string> = {
  fit: 'Click the screen or use Enter for actual size. Click again or press F to fit.',
  fill: 'Crops the edges. Click the screen or use Enter for actual size, or press F to fit.',
  actual: 'Use the arrow keys to move. Click the screen or use Enter to go back, or press F to fit.',
};

/** A finger on the picture shows and hides the controls. */
const TOUCH_HINTS: Record<Framing['kind'], string> = {
  fit: 'Shows the whole screen.',
  fill: 'Fills the window and cuts off the edges.',
  actual: 'Drag the screen to move around.',
};

function SoundControl({ sound, onSound }: { sound: ViewerSound; onSound: (event: ViewerSoundEvent) => void }) {
  if (sound.kind === 'blocked') {
    return (
      <Button variant="primary" icon="speaker-off" onClick={() => onSound({ kind: 'toggle' })}>
        Turn on sound
      </Button>
    );
  }
  const muted = sound.kind === 'muted';
  return (
    <>
      <IconButton
        icon={muted ? 'speaker-off' : 'speaker'}
        label={muted ? 'Unmute' : 'Mute'}
        variant={muted ? 'danger' : 'ghost'}
        onClick={() => onSound({ kind: 'toggle' })}
      />
      <div className="viewer-volume">
        <Slider
          hideLabel
          label="Volume"
          value={muted ? 0 : sound.volume}
          format={percent}
          onChange={(volume) => onSound({ kind: 'volume', volume })}
        />
      </div>
    </>
  );
}
