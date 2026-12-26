import { Switch } from '@/components/ui/switch';
import type { GroupSnapshot } from '@/generated/protocol';
import { useCommand } from '../../session/groups-context';
import { CommandError } from '../command-error';

/** What the members of a group can see about you. Rows of a `SettingsGroup`. */
export function Visibility({ group }: { group: GroupSnapshot }) {
  const online = useCommand();
  const voice = useCommand();
  const { id: groupId, showPresence, showVoice, voiceEnabled } = group;
  return <>
    <Switch label="Show me as online" checked={showPresence} busy={online.busy} onChange={visible => void online.run({ type: 'setPresence', groupId, visible })}
      description="People in this group see when you are online on this device." />
    {showPresence && showVoice !== undefined && voiceEnabled &&
      <Switch label="Show which call I’m in" checked={showVoice} busy={voice.busy}
        onChange={includeVoice => void voice.run({ type: 'setPresence', groupId, visible: true, includeVoice })}
        description="People in the same call always see you." />}
    <CommandError failure={online.failure ?? voice.failure} />
  </>;
}
