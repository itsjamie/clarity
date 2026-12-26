import { act, render, screen } from '@testing-library/react';

import { profilesForMode, type CaptureMode } from '@/lib/webrtc/profiles';

import type { Capture } from '../session/capture-machine';
import { PresenterSession } from '../session/presenter-session';
import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';
import { PresenterStats } from './presenter-stats';

const live = (settings: MediaTrackSettings): Capture => ({
  kind: 'live',
  stream: { getVideoTracks: () => [{ getSettings: () => settings }] } as unknown as MediaStream,
  settings: { contentHint: 'text', hasAudio: false, requested: { mode: 'text', resolution: '1440p' } },
  sourceChange: null,
});

/** `watching`: what each connection was made for. It is on its lowest level right now. */
function stats(capture: Capture, captureMode: CaptureMode = 'text', watching: readonly CaptureMode[] = []) {
  const session = new PresenterSession('room', 'secret', 'http://localhost/r/room');
  const peerStatuses = Object.fromEntries(watching.map((mode, peerId): [string, PresenterPeerStatus] => [String(peerId), {
    peerId: String(peerId), connectionState: 'connected', iceState: 'connected', signalingState: 'stable',
    profile: profilesForMode(mode).at(-1)!, qualityNote: null, weak: false, iceRestartCount: 0, recovery: { kind: 'healthy' },
  }]));
  const state = { ...session.getSnapshot(), captureMode, capture, peerStatuses };
  return (
    <PresenterStats session={session} state={state} codecModes={['auto']} bitrate={undefined} samples={[]} />
  );
}

describe('what the Stats tab says about your own screen', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('comes first, also before anybody watches', () => {
    const { container } = render(stats(live({ width: 2560, height: 1440, frameRate: 30 })));
    expect(container.querySelector('.room-stats')!.firstElementChild)
      .toHaveTextContent('Your screen: 2560 × 1440, 30 pictures a second, at most 18 Mbit/s');
  });

  it('follows a shared window that changes its size, and the quality', () => {
    const settings = { width: 1280, height: 800, frameRate: 29.97 };
    const { rerender } = render(stats(live(settings)));
    Object.assign(settings, { width: 1900, height: 1000 });
    act(() => { vi.advanceTimersByTime(1_000); });
    expect(screen.getByText('Your screen: 1900 × 1000, 30 pictures a second, at most 18 Mbit/s')).toBeInTheDocument();
    rerender(stats(live(settings), 'motion'));
    expect(screen.getByText('Your screen: 1900 × 1000, 30 pictures a second, at most 24 Mbit/s')).toBeInTheDocument();
  });

  it.each<[string, CaptureMode, CaptureMode[], number]>([
    ['whoever watches keeps the old one', 'text', ['motion'], 24],
    ['someone joined after it too', 'text', ['motion', 'text'], 24],
    ['only the new one is in use', 'text', ['text'], 18],
    ['a single one joined after it', 'motion', ['text', 'motion'], 24],
    ['nobody joined after it', 'motion', ['text'], 18],
  ])('names the highest limit in use once Best for was changed: %s', (_, chosen, watching, limit) => {
    render(stats(live({}), chosen, watching));
    expect(screen.getByText(`Your screen: at most ${limit} Mbit/s`)).toBeInTheDocument();
  });

  it('leaves out what the browser does not tell', () => {
    render(stats(live({})));
    expect(screen.getByText('Your screen: at most 18 Mbit/s')).toBeInTheDocument();
  });

  it.each<Capture>([{ kind: 'idle' }, { kind: 'paused', by: 'you' }])('is not there while nothing is captured: $kind', (capture) => {
    render(stats(capture));
    expect(screen.queryByText(/Your screen/u)).not.toBeInTheDocument();
  });
});
