import { BestFor } from '@/components/room/best-for';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { SettingsGroup } from '@/components/ui/settings-group';
import { Switch } from '@/components/ui/switch';
import type { ShareSnapshot } from '@/features/voice/share-publisher';
import { notSharing } from '@/features/voice/share-publisher-machine';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { soundHint } from '@/lib/media/missing-sound';

export interface ShareChoice { profile: 'text' | 'motion'; audio: boolean }

/** What a shared screen is for and whether its sound comes along. The browser
 * then asks which screen, window or tab. */
export function ShareDialog({ engine, snapshot, choice, onChange, onClose }: {
  engine: VoiceEngine; snapshot: VoiceSnapshot; choice: ShareChoice; onChange: (choice: ShareChoice) => void; onClose: () => void;
}) {
  const { sharing } = snapshot;
  return (
    <Dialog title={notSharing(sharing.kind) ? 'Share your screen' : 'Share something else'} onClose={onClose} subtitle={meanwhile(sharing)} footer={<>
        <Button size="lg" onClick={onClose}>Cancel</Button>
        <Button size="lg" variant="primary" onClick={() => {
          onClose();
          engine.share(choice.profile, choice.audio);
        }}>Choose a screen</Button>
      </>}>
      <SettingsGroup>
        <BestFor value={choice.profile} onChange={profile => onChange({ ...choice, profile })} />
        <Switch label="Share sound" checked={choice.audio} description={soundHint()}
          onChange={audio => {
            // Nobody goes on hearing something that the switch says is off.
            engine.shareSound(audio);
            onChange({ ...choice, audio });
          }} />
      </SettingsGroup>
    </Dialog>
  );
}

/** What the others get while you choose. */
function meanwhile(sharing: ShareSnapshot): string {
  if (sharing.kind === 'paused') return 'Your screen stays paused until you choose.';
  if (sharing.kind !== 'live') return 'People in the call choose whether to watch.';
  return `Everyone keeps seeing${sharing.source.sound === 'on' ? ' and hearing' : ''} what you share now until you choose.`;
}
