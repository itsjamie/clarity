import { Button, IconButton, type ButtonSize } from '@/components/ui/button';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { useLasting } from '@/hooks/use-lasting';

/** The microphone and the sound of the call. With push to talk, the microphone
 * is a button to hold. Labels say what a press does. */
export function MicButtons({ engine, snapshot, size = 'md' }: { engine: VoiceEngine; snapshot: VoiceSnapshot; size?: ButtonSize }) {
  const { muted, deafened, pushToTalk, requesting, notice } = snapshot;
  // The browser mostly answers at once. Only a question to the user takes longer.
  const asking = useLasting(requesting, 500);
  const broken = !!notice && notice !== 'reconnected';
  return <>
    {pushToTalk ? <Button data-hold-to-talk="" className="hold-to-talk" icon={muted ? 'mic-off' : 'mic'} variant={muted ? 'neutral' : 'live'} size={size} disabled={deafened}
      onPointerDown={event => {
        if (!event.isPrimary || event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        engine.keyDown();
      }}
      onPointerUp={() => engine.keyUp()} onPointerCancel={() => engine.keyUp()}
      onLostPointerCapture={() => engine.keyUp()} onBlur={() => engine.keyUp()}
    >Hold to talk</Button>
      : <IconButton icon={asking ? 'close' : muted ? 'mic-off' : 'mic'} size={size} variant={muted ? 'danger' : 'neutral'} disabled={deafened}
        label={asking ? 'Cancel opening the microphone' : !muted ? 'Mute' : broken ? 'Try the microphone again' : 'Unmute'}
        onClick={() => engine.mute(requesting || !muted)} />}
    <IconButton icon={deafened ? 'headphones-off' : 'headphones'} label={deafened ? 'Undeafen' : 'Deafen'} size={size}
      variant={deafened ? 'danger' : 'neutral'} onClick={() => engine.deafen(!deafened)} />
  </>;
}
