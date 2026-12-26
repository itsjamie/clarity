import { SettingsGroup } from '@/components/ui/settings-group';
import { Switch } from '@/components/ui/switch';
import { savesData, useLessMotion } from '@/hooks/use-media';
import { useAppSettings } from '../use-app-settings';

/** What moves on screen. */
export function AppearanceSection() {
  const [{ playGifs }, update] = useAppSettings();
  const less = useLessMotion();
  const why = less ? 'Your system asks for less motion' : savesData() && 'Your browser is set to save data';
  return <SettingsGroup>
    <Switch label="Play GIFs by themselves" checked={playGifs} onChange={playGifs => update({ playGifs })}
      description={why ? why + ', so they wait for a press either way.' : 'Turn it off, and each one waits for a press.'} />
  </SettingsGroup>;
}
