import { VoiceChoices } from '@/features/voice/components/voice-choices';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';

const paths = {
  direct: 'Connected directly to your server. ', relay: 'Connected through your server’s relay. ',
  mixed: 'Connected directly and through your server’s relay. ', unknown: '', interrupted: '',
} as const;

/** How this browser reaches the server during a call, and who could listen. */
export function VoicePrivacy({ path = 'unknown' }: { path?: VoiceSnapshot['path'] }) {
  return <p className="quiet">{paths[path]}Whoever runs the voice server can access the audio and video of a call.</p>;
}

/** The choices for calls, during one. A test borrows the microphone, and the call
 * gets it back as it was. */
export function AudioSettings({ engine, snapshot }: { engine: VoiceEngine; snapshot: VoiceSnapshot }) {
  return <>
    <VoiceChoices engine={engine} snapshot={snapshot} />
    <VoicePrivacy path={snapshot.path} />
  </>;
}
