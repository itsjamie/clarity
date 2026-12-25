import { useSyncExternalStore } from 'react';
import { Banner } from '@/components/ui/banner';
import { Button } from '@/components/ui/button';
import { Dialog } from '@/components/ui/dialog';
import { SettingsGroup } from '@/components/ui/settings-group';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { useNow } from '@/hooks/use-now';
import { capturesSound } from '@/lib/media/missing-sound';
import { useCallMedia, useGroupsSession } from '../../session/groups-context';
import { playTime } from '../../session/media-words';
import type { ScreenRecording as State } from '../../session/screen-recording-machine';
import { RecordingLook } from './recording-look';

/** A recording of the screen, wherever someone goes meanwhile: the question
 * before it, the bar while it runs, and the look at it. */
export function ScreenRecording() {
  const { recorder } = useGroupsSession();
  const state = useSyncExternalStore(recorder.subscribe, recorder.getSnapshot);
  switch (state.kind) {
    case 'none': return null;
    case 'asking': case 'choosing': return <Question state={state} />;
    case 'recording': case 'finishing': return <RecordingBar state={state} />;
    case 'look': return <RecordingLook key={state.film.nonce} {...state} />;
  }
}

/** The browser asks which screen. Only here can someone be heard in it too. */
function Question({ state }: { state: Extract<State, { kind: 'asking' | 'choosing' }> }) {
  const { recorder } = useGroupsSession();
  const calling = useCallMedia()?.snapshot.kind === 'connected';
  const opening = state.microphone.kind === 'opening';
  return (
    <Dialog title="Record your screen" subtitle="Up to 2 minutes. You see it before anyone else does." onClose={recorder.leave} footer={<>
        <Button size="lg" onClick={recorder.leave}>Cancel</Button>
        <Button size="lg" variant="primary" busy={state.kind === 'choosing'} disabled={opening} onClick={() => void recorder.choose()}>Choose a screen</Button>
      </>}>
      {'problem' in state && state.problem && <Banner tone="error">{state.problem}</Banner>}
      <SettingsGroup>
        <Switch label="Include my microphone" checked={state.microphone.kind !== 'off'} busy={opening}
          description={calling ? 'You’ll be muted in the call.' : undefined} onChange={on => void recorder.include(on)} />
      </SettingsGroup>
      <p className="quiet">{capturesSound() ? 'For sound, turn it on in the browser when you choose.' : 'This browser can’t record the sound of your screen.'}</p>
    </Dialog>
  );
}

function RecordingBar({ state: { kind, microphone, since } }: { state: Extract<State, { since: number }> }) {
  const { recorder } = useGroupsSession();
  const call = useCallMedia()?.snapshot;
  if (kind === 'finishing') return <aside className="recording-bar" aria-label="Screen recording"><Spinner /><p role="status">Getting your recording ready…</p></aside>;
  return (
    <aside className="recording-bar ui-recording" aria-label="Screen recording">
      <div className="recording-bar__words">
        <p><strong><span role="status">Recording your screen{microphone && ' and microphone'}</span> <Clock since={since} /></strong></p>
        {microphone && call?.kind === 'connected' && call.muted && <p>You’re muted in the call</p>}
      </div>
      <Button size="sm" onClick={recorder.stop}>Stop</Button>
    </aside>
  );
}

function Clock({ since }: { since: number }) {
  return <span role="timer" className="recording-bar__time">{playTime((useNow(250) - since) / 1000)}</span>;
}
