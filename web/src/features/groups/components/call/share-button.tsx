import { useEffect, useRef } from 'react';
import { IconButton, type ButtonSize } from '@/components/ui/button';
import { returnFocus } from '@/components/ui/focus';
import { notSharing } from '@/features/voice/share-publisher-machine';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { useChooseShare } from '../../session/groups-context';
import { canShare } from './can-share';

/** What the button does not say about a share that goes on. */
const running: Partial<Record<VoiceSnapshot['sharing']['kind'], string>> = {
  starting: 'Your screen is about to be shared', live: 'You’re sharing your screen', paused: 'Your screen is paused',
};

/** Starts or stops sharing your screen. It stays one button, so the keyboard
 * keeps its place while the browser asks what to share. */
export function ShareButton({ engine, snapshot: { sharing: { kind } }, size = 'md' }: { engine: VoiceEngine; snapshot: VoiceSnapshot; size?: ButtonSize }) {
  const chooseShare = useChooseShare();
  const button = useRef<HTMLButtonElement>(null);
  const choosing = kind === 'choosing';
  useEffect(() => {
    if (!choosing) return;
    const { current } = button;
    // Whatever else asked, such as a message with a button, may be gone by then.
    return () => { if (document.activeElement === document.body) returnFocus(current); };
  }, [choosing]);
  const idle = notSharing(kind);
  if (idle && !canShare()) return null;
  // Red is for a microphone that is off, and for leaving. A share is on.
  return <IconButton ref={button} size={size} icon="share-screen" variant={idle || choosing ? 'neutral' : 'live'}
    label={idle ? 'Share screen' : choosing ? 'Cancel sharing' : 'Stop sharing'} aria-description={running[kind]}
    onClick={idle ? chooseShare : () => engine.stopShare()} />;
}
