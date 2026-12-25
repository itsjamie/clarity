import { AudioSettings, VoicePrivacy } from '@/features/groups/components/call/audio-settings';
import { useCallMedia, useGroups, useGroupsSession } from '@/features/groups/session/groups-context';
import { VoiceChoices } from '@/features/voice/components/voice-choices';
import { useVoiceSetup } from '@/features/voice/use-voice-setup';

/** The choices for calls. They need no call, and during one they act on it. */
export function VoiceSection() {
  const media = useCallMedia();
  const { roster } = useGroups();
  const groups = roster.filter(group => !group.direct);
  return <>
    <p className="quiet">This browser keeps these choices for every call.</p>
    {media?.snapshot.kind === 'connected' ? <AudioSettings {...media} /> : <>
      <Setup />
      {groups.length > 0 && !groups.some(group => group.voiceEnabled)
        ? <p className="quiet">Calls aren’t available on this server. Whoever runs it can turn them on.</p> : <VoicePrivacy />}
    </>}
  </>;
}

function Setup() {
  const { refresh, ...setup } = useVoiceSetup(useGroupsSession().media.preferences);
  return <VoiceChoices {...setup} onAllowed={refresh} />;
}
