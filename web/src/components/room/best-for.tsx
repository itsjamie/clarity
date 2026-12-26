import { Segmented } from '@/components/ui/segmented';
import { SettingsRow } from '@/components/ui/settings-group';
import type { CaptureMode } from '@/lib/webrtc/profiles';

const DETAILS: Record<CaptureMode, string> = {
  text: 'Keeps small text sharp, with fewer pictures a second.',
  motion: 'Keeps movement smooth, for games and videos.',
};

/** What a shared screen is for, as a row of a `SettingsGroup`. */
export function BestFor({ value, onChange }: { value: CaptureMode; onChange: (mode: CaptureMode) => void }) {
  return (
    <SettingsRow title="Best for" description={DETAILS[value]}>
      <Segmented
        label="Best for"
        value={value}
        options={[{ value: 'text', label: 'Text' }, { value: 'motion', label: 'Motion' }]}
        onChange={onChange}
      />
    </SettingsRow>
  );
}
