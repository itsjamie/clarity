import type { ReactNode } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button, IconButton } from '@/components/ui/button';
import type { MicNotice, VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { capturesSound, soundMissing } from '@/lib/media/missing-sound';
import { useChooseShare, useShowAudioSettings } from '../../session/groups-context';
import { missingOutput } from './missing-output';

const microphone: Record<Exclude<MicNotice, 'reconnected' | 'missing'>, string> = {
  blocked: 'Your browser blocks the microphone. Allow it for this site, then try again.',
  failed: 'Your microphone isn’t working. You can still listen.',
  ended: 'Your microphone was disconnected, so you’re muted.',
};

/** What needs attention in a call that goes on. Each says what happened, and has
 * the button that helps. What someone read goes away with the other one. */
export function CallProblems({ engine, snapshot }: { engine: VoiceEngine; snapshot: VoiceSnapshot }) {
  const chooseShare = useChooseShare();
  const showSettings = useShowAudioSettings();
  const { notice, sharing, playbackBlocked, muted, path } = snapshot;
  const quiet = () => engine.mute(true);
  const silent = missingOutput(snapshot);
  const refused = (sharing.kind === 'live' || sharing.kind === 'paused') && sharing.change.kind === 'refused';
  return <>
    {path === 'interrupted' && <Banner tone="warning">Nobody can hear you until the connection is back.</Banner>}
    {notice === 'reconnected' ? <Notice tone="info" action="Unmute" onAction={() => engine.mute(false)} onDismiss={quiet}>You’re back, and muted.</Notice>
      : notice === 'missing' ? !silent && <Notice tone="warning" action="Audio settings" onAction={showSettings} onDismiss={quiet}>
        The microphone you chose isn’t connected, so you’re muted.</Notice>
      : notice && <Notice tone="warning" action="Try again" onAction={() => engine.mute(false)} onDismiss={quiet}>{microphone[notice]}</Notice>}
    {/* A headset takes both away. */}
    {silent && <Banner tone="warning" action={<Button size="sm" onClick={showSettings}>Audio settings</Button>}>
      {notice === 'missing' ? 'The microphone and speakers you chose aren’t connected, so you’re muted and hear nothing.'
        : 'Your speakers are gone. Reconnect them or choose others.' + (muted ? '' : ' Your microphone is still on.')}</Banner>}
    {playbackBlocked && <Banner tone="warning" action={<Button size="sm" onClick={() => engine.resumeAudio()}>Turn on sound</Button>}>
      Your browser is holding back the sound of this call.</Banner>}
    {(sharing.kind === 'closed' || sharing.kind === 'lost') && <Notice tone="info" action="Share screen" onAction={chooseShare} onDismiss={() => engine.dismissShare()}>
      {sharing.kind === 'closed' ? 'What you shared was closed, so sharing ended.' : 'The connection was lost, so sharing ended.'}</Notice>}
    {sharing.kind === 'failed' && <Notice tone="error" action="Share screen" onAction={chooseShare} onDismiss={() => engine.dismissShare()}>
      {sharing.reason === 'blocked' ? 'Your computer blocks screen sharing for this browser. Allow it in the system settings, then try again.'
        : 'Your screen couldn’t be shared. Try again or pick another.'}</Notice>}
    {refused ? <Notice tone="error" action="Change source" onAction={chooseShare} onDismiss={() => engine.dismissShare()}>
      That couldn’t be shared, so nothing changed. Pick something else.</Notice>
      : sharing.kind === 'live' && sharing.source.sound === 'missing' && <Notice tone="info" action={capturesSound() && 'Change source'}
        onAction={chooseShare} onDismiss={() => engine.dismissShare()}>{soundMissing()}</Notice>}
  </>;
}

function Notice({ tone, action, onAction, onDismiss, children }: {
  tone: 'info' | 'warning' | 'error'; action: string | false; onAction: () => void; onDismiss: () => void; children: ReactNode;
}) {
  return <Banner tone={tone} action={<>
    {action && <Button size="sm" onClick={onAction}>{action}</Button>}
    <IconButton icon="close" label="Dismiss" size="sm" onClick={onDismiss} />
  </>}>{children}</Banner>;
}
