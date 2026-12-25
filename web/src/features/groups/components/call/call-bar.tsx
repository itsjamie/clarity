import type { ReactNode } from 'react';
import { IconButton } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { touchFirst } from '@/hooks/use-media';
import { useGroups, useShowAudioSettings } from '../../session/groups-context';
import { MicButtons } from './mic-buttons';
import { ShareButton } from './share-button';

/** What you can always do in a call. Children stand at its start. */
export function CallBar({ live, children }: { live: { engine: VoiceEngine; snapshot: VoiceSnapshot } | undefined; children?: ReactNode }) {
  const { call, leaveCall } = useGroups();
  const showSettings = useShowAudioSettings();
  return (
    <div className="call__bar" role="group" aria-label="Call controls">
      <div className="call__bar-start">{children}</div>
      <div className="call__controls">
        {live && <>
          <MicButtons {...live} size="lg" />
          <ShareButton {...live} size="lg" />
          <IconButton icon="settings" label="Audio settings" size="lg" variant="neutral" onClick={showSettings} />
        </>}
        <IconButton icon="leave-call" label="Leave call" size="lg" variant="danger" disabled={call.kind === 'leaving'} onClick={leaveCall} />
      </div>
      <div className="call__bar-end">{live?.snapshot.pushToTalk && <TalkState {...live.snapshot} />}</div>
    </div>
  );
}

/** The key of push to talk, and whether it is down. For a finger the button says it all. */
function TalkState({ muted, deafened }: Pick<VoiceSnapshot, 'muted' | 'deafened'>) {
  if (deafened || touchFirst()) return null;
  return <p className="call__talk" data-heard={!muted || undefined}>{muted
    ? <>Hold <span className="ui-keys"><kbd>V</kbd></span> to talk</>
    : <><Icon name="mic" size={16} />You can be heard</>}</p>;
}
