import { BestFor } from '@/components/room/best-for';
import { Select } from '@/components/ui/field';
import { Segmented } from '@/components/ui/segmented';
import { SettingsGroup, SettingsRow } from '@/components/ui/settings-group';
import { Switch } from '@/components/ui/switch';
import { CodecCapabilityService, type CodecMode } from '@/lib/webrtc/codec-capability-service';
import { useAppSettings } from '../use-app-settings';

/** What a new room starts with. The room has the same choices for itself. A call
 * only knows what a screen is best for. */
export function SharingSection() {
  const [settings, update] = useAppSettings();
  const codecs = new CodecCapabilityService().supportedModes();
  return <>
    <p className="quiet">New rooms start with these. Calls use only “Best for”, and ask you each time.</p>
    <SettingsGroup>
      <BestFor value={settings.captureMode} onChange={captureMode => update({ captureMode })} />
      <SettingsRow title="Largest size" description="Smaller sources keep their own size.">
        <Segmented label="Largest size" value={settings.captureResolution} onChange={captureResolution => update({ captureResolution })}
          options={[{ value: '1440p', label: '1440p' }, { value: '4k', label: '4K' }]} />
      </SettingsRow>
      <Switch label="Share sound" description="The sound of what you share, when it has any. Never your microphone."
        checked={settings.captureAudio} onChange={captureAudio => update({ captureAudio })} />
      <Switch label="Adapt to slow connections" description="Lowers the quality only for whoever can’t keep up."
        checked={settings.qualityStrategy === 'adaptive'} onChange={adapt => update({ qualityStrategy: adapt ? 'adaptive' : 'fixed' })} />
      <SettingsRow title="Preferred codec" description="Viewers whose device can’t play it get another one.">
        {control => <Select {...control} value={codecs.includes(settings.codecMode) ? settings.codecMode : 'auto'}
          onChange={event => update({ codecMode: event.target.value as CodecMode })}>
          {codecs.map(mode => <option key={mode} value={mode}>{mode === 'auto' ? 'Automatic' : mode}</option>)}
        </Select>}
      </SettingsRow>
    </SettingsGroup>
  </>;
}
