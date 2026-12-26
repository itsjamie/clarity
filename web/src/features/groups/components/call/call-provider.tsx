import { useCallback, useState, type ReactNode } from 'react';
import { ConfirmDialog, Dialog } from '@/components/ui/dialog';
import { notSharing } from '@/features/voice/share-publisher-machine';
import type { VoiceEngine } from '@/features/voice/voice-engine';
import { loadAppSettings } from '@/lib/settings/app-settings';
import { inCall } from '../../session/call-state';
import { ChooseShare, EnterCall, ShowAudioSettings, useCallMedia, useGroups, useGroupsSession } from '../../session/groups-context';
import type { VoiceTarget } from '../../session/voice-session-machine';
import { AudioSettings } from './audio-settings';
import { ShareDialog, type ShareChoice } from './share-dialog';
import { useTalkKey } from './use-talk-key';

/** What every row, button and command of a call shares, on any page: one way
 * in, one dialog to share a screen, one for the devices, and the key to talk. */
export function CallProvider({ children }: { children: ReactNode }) {
  const session = useGroupsSession();
  const media = useCallMedia();
  const { go } = useGroups();
  const [asked, ask] = useState<VoiceTarget>();
  /** A dialog belongs to one call. The next one has an engine of its own. */
  const [dialog, show] = useState<{ kind: 'share' | 'audio'; engine: VoiceEngine }>();
  /** What someone chose here last. */
  const [choice, remember] = useState<ShareChoice>();
  const live = media?.snapshot.kind === 'connected' ? media : undefined;
  useTalkKey(live?.engine, !!live && live.snapshot.pushToTalk && !live.snapshot.deafened);

  const join = useCallback((target: VoiceTarget) => {
    ask(undefined);
    session.join(target);
    go({ kind: 'call' });
  }, [go, session]);
  /** It joins muted and shows the call. Joining another channel ends the shared
   * screen, so that asks first. */
  const enter = useCallback((target: VoiceTarget) => {
    if (inCall(session.getSnapshot().call, target)) return go({ kind: 'call' });
    const sharing = session.media.getSnapshot()?.snapshot.sharing.kind;
    if (sharing && !notSharing(sharing)) ask(target);
    else join(target);
  }, [go, join, session]);
  const open = useCallback((kind: 'share' | 'audio') => {
    const engine = session.media.getSnapshot()?.engine;
    if (engine) show({ kind, engine });
  }, [session]);
  const chooseShare = useCallback(() => open('share'), [open]);
  const showAudioSettings = useCallback(() => open('audio'), [open]);
  const close = () => show(undefined);
  const shown = live && dialog?.engine === live.engine ? dialog.kind : undefined;
  return (
    <EnterCall.Provider value={enter}>
      <ChooseShare.Provider value={chooseShare}>
        <ShowAudioSettings.Provider value={showAudioSettings}>{children}</ShowAudioSettings.Provider>
      </ChooseShare.Provider>
      {asked && <ConfirmDialog title="Switch calls?" body="You’re sharing your screen. Switching stops it."
        confirm="Switch and stop sharing" cancel="Stay in call" onConfirm={() => join(asked)} onCancel={() => ask(undefined)} />}
      {live && shown === 'share' && <ShareDialog {...live} choice={choice ?? { profile: loadAppSettings().captureMode, audio: false }} onChange={remember} onClose={close} />}
      {live && shown === 'audio' && <Dialog title="Audio settings" width={520} onClose={close}><AudioSettings {...live} /></Dialog>}
    </EnterCall.Provider>
  );
}
