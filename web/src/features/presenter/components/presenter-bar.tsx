import { BarButton } from '@/components/room/bar-button';
import { Popover } from '@/components/ui/popover';
import { Segmented } from '@/components/ui/segmented';
import { Switch } from '@/components/ui/switch';
import { soundHint, soundMissing } from '@/lib/media/missing-sound';

import type { Capture } from '../session/capture-machine';
import type { PresenterSession, PresenterSessionState } from '../session/presenter-session';
import { sharedSound } from './presenter-view';

interface BarProps {
  session: PresenterSession;
  state: PresenterSessionState;
}

/** While nothing is shared the bar holds little enough for words at any width. */
const roomForWords = ({ kind }: Capture) => (kind === 'live' ? undefined : 0);

/** What is there while the screen is shared, and what to set up before it is. */
export function SharingControls({ session, state }: BarProps) {
  const { capture, pointer } = state;
  return (
    <>
      {capture.kind === 'live' && (
        <>
          <BarButton icon="pause" label="Pause" variant="neutral" onClick={() => void session.pauseSharing()} />
          <BarButton
            icon="share-screen"
            label="Change source"
            variant="neutral"
            busy={capture.sourceChange !== null}
            onClick={() => void session.changeSource()}
          />
          <BarButton
            icon="pointer"
            label="Pointers"
            note="Let viewers point and draw on the shared screen for everyone to see."
            pressed={pointer.kind !== 'disabled'}
            onClick={() => session.togglePointers()}
          />
        </>
      )}
      <SoundControl session={session} state={state} />
      <QualityControl session={session} state={state} />
    </>
  );
}

/** Stopping never waits for the server. */
export function StopSharing({ session, capture }: { session: PresenterSession; capture: Capture }) {
  if (capture.kind !== 'live' && capture.kind !== 'paused') return null;
  return (
    <BarButton
      icon="stop-share"
      label="Stop sharing"
      variant="danger"
      // The one control that nobody should have to guess, so it is the last to lose its word.
      wordsFrom={380}
      onClick={() => void session.stopSharing()}
    />
  );
}

/** The icon is what the others hear now, and the switch what they should. */
function SoundControl({ session, state: { capture, audioRequested } }: BarProps) {
  const sound = sharedSound(capture, audioRequested);
  const note = capture.kind === 'live'
    ? { on: 'The others hear what you share.', off: 'The others hear nothing of what you share.', missing: soundMissing() }[sound]
    : soundHint();
  return (
    <Popover
      label="Sound"
      width={296}
      className="presenter-popover"
      trigger={(props) => (
        <BarButton
          {...props}
          icon={sound === 'on' ? 'speaker' : 'speaker-off'}
          label="Sound"
          note={note}
          wordsFrom={roomForWords(capture)}
        />
      )}
    >
      <Switch
        label="Share sound"
        description={note}
        checked={audioRequested}
        onChange={(audio) => void session.setPreferences({ audioRequested: audio })}
      />
    </Popover>
  );
}

function QualityControl({ session, state: { capture, captureMode, captureResolution, qualityStrategy } }: BarProps) {
  const requested = capture.kind === 'live' ? capture.settings.requested : null;
  const waits = requested !== null && (requested.mode !== captureMode || requested.resolution !== captureResolution);
  return (
    <Popover
      label="Quality"
      width={296}
      className="presenter-popover"
      trigger={(props) => (
        <BarButton {...props} icon="signal" label="Quality" wordsFrom={roomForWords(capture)} />
      )}
    >
      <div>
        <h3>Best for</h3>
        <Segmented
          full
          label="Best for"
          value={captureMode}
          options={[{ value: 'text', label: 'Text' }, { value: 'motion', label: 'Motion' }]}
          onChange={(mode) => void session.setPreferences({ captureMode: mode })}
        />
      </div>
      <div>
        <h3>Largest size</h3>
        <Segmented
          full
          label="Largest size"
          value={captureResolution}
          options={[{ value: '1440p', label: '1440p' }, { value: '4k', label: '4K' }]}
          onChange={(resolution) => void session.setPreferences({ captureResolution: resolution })}
        />
      </div>
      <Switch
        label="Adapt to slow connections"
        description="Lowers the quality only for whoever can’t keep up."
        checked={qualityStrategy === 'adaptive'}
        onChange={(adapt) => void session.setPreferences({ qualityStrategy: adapt ? 'adaptive' : 'fixed' })}
      />
      {waits && <p className="room-note">Takes full effect when you change the source.</p>}
    </Popover>
  );
}
