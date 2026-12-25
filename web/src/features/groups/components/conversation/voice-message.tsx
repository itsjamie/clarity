import { useLayoutEffect, useSyncExternalStore } from 'react';
import { Button, IconButton } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import type { Conversation } from '../../session/channel-machine';
import type { MediaInfo } from '../../session/file-machine';
import { useGroupsSession } from '../../session/groups-context';
import { mediaWords } from '../../session/media-words';
import { useTabStop } from './tab-stop';
import { save, useFile } from './use-file';
import { usePlayer } from './use-player';
import { VoiceControls } from './voice-controls';

/** A voice message that came with a message. Its file moves at the first press. */
export function VoiceMessage({ at, messageId, file }: { at: Conversation; messageId: string; file: MediaInfo }) {
  const { player } = useGroupsSession();
  const speed = useSyncExternalStore(player.subscribe, () => player.speed);
  const state = usePlayer(messageId);
  useLayoutEffect(() => player.show(messageId), [messageId, player]);
  const { view, download } = useFile(at, messageId, file);
  const tabIndex = useTabStop();
  const problem = state.kind === 'foreign' ? 'Your browser can’t play this voice message. Download it to listen to it.'
    : state.kind === 'failed' ? state.error : view.kind === 'error' && view.error;
  return <div className="attachment" role="group" aria-label={mediaWords('voice', file.milliseconds)}>
    <VoiceControls clip={{ id: messageId, milliseconds: file.milliseconds, from: { at, media: file } }} waveform={file.waveform}>
      <Tooltip label="Speed"><Button size="sm" variant="ghost" className="voice__speed" tabIndex={tabIndex} aria-label={'Speed ' + speed + '×'}
        onClick={player.faster}>{speed}×</Button></Tooltip>
      <IconButton icon="download" label="Download voice message" size="sm" tabIndex={tabIndex} busy={view.kind === 'pending'}
        onClick={() => 'file' in state ? save(state.file, file.name) : download()} />
    </VoiceControls>
    {problem && <p className="attachment__error" role="alert">{problem}</p>}
  </div>;
}
