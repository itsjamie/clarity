import type { SignalingState } from '@/lib/signaling/signaling-client';

import type { Capture } from '../session/capture-machine';
import type { PresenterConnection } from '../session/connection-machine';
import type { PresenterSessionState } from '../session/presenter-session';
import type { PresenterPeerStatus } from '../webrtc/presenter-connection-manager';
import { places, presenterView, uploadBitrate, type PresenterView } from './presenter-view';

const connected: PresenterConnection = { kind: 'connected' };

function live(displaySurface?: string, label = 'screen:0:0'): Capture {
  return {
    kind: 'live',
    stream: { getVideoTracks: () => [{ label }] } as unknown as MediaStream,
    settings: {
      displaySurface, contentHint: 'text', hasAudio: false, requested: { mode: 'text', resolution: '1440p' },
    },
    sourceChange: null,
  };
}

function view(
  capture: Capture, connection: PresenterConnection = connected,
  more: {
    signaling?: SignalingState;
    canShare?: boolean;
    receipt?: PresenterSessionState['receipt'];
    statuses?: PresenterSessionState['peerStatuses'];
  } = {},
): PresenterView {
  return presenterView({
    capture, connection, signaling: 'connected', receipt: { kind: 'waiting' }, statuses: {},
    policy: 'approvalRequired', canShare: true, ...more,
  });
}

function messageOf(shown: PresenterView) {
  if (shown.kind === 'picture') throw new Error('There is a picture and no message.');
  return shown.message;
}

describe('the places of a room', () => {
  it.each([
    [0, 1, '0 of 1 place taken.'],
    [2, 4, '2 of 4 places taken.'],
    [4, 4, '4 of 4 places taken.'],
    [3, 2, '3 are here and can stay. Nobody else gets in.'],
  ])('%i people with a limit of %i', (taken, limit, words) => {
    expect(places(taken, limit)).toBe(words);
  });
});

describe('what goes out', () => {
  const sends = (bitrate?: number) => ({ metrics: { bitrate } }) as unknown as PresenterPeerStatus;

  it('is everything that is measured together', () => {
    expect(uploadBitrate({ june: sends(2_000_000), rowan: sends(500_000), ada: sends() })).toBe(2_500_000);
  });

  it('is nothing while nobody watches, and unknown before the first measurement', () => {
    expect(uploadBitrate({})).toBe(0);
    expect(uploadBitrate({ june: sends() })).toBeUndefined();
  });
});

describe('what the presenter page says', () => {
  it('offers to share as the first thing in an open room, and the invite after it', () => {
    const shown = view({ kind: 'idle' });
    expect(shown).toMatchObject({ kind: 'message', phrase: 'Not sharing' });
    expect(messageOf(shown)).toMatchObject({
      title: 'Share your screen', text: 'Only people you let in can watch.', actions: ['share', 'copy-invite'],
    });
  });

  it('names what is shared without the internal id of the browser', () => {
    expect(view(live('monitor'))).toEqual({ kind: 'picture', phrase: 'Sharing your entire screen', live: true });
  });

  it('tells who was the first to see the screen, for as long as it gets through', () => {
    const receipt = { kind: 'received', peerId: 'june', name: 'June' } as const;
    const june = (connectionState: RTCPeerConnectionState) => ({
      june: { connectionState, recovery: { kind: 'healthy' } } as unknown as PresenterPeerStatus,
    });
    expect(view(live('monitor'), connected, { receipt, statuses: june('connected') }))
      .toMatchObject({ phrase: 'June is watching', live: true });
    for (const statuses of [june('disconnected'), {}]) {
      expect(view(live('monitor'), connected, { receipt, statuses }))
        .toMatchObject({ phrase: 'Sharing your entire screen' });
    }
  });

  it('is not live while the server is out of reach, though the screen is still shared', () => {
    expect(view(live('window'), { kind: 'reconnecting', since: 0 })).toEqual({
      kind: 'picture', phrase: 'Sharing a window', live: false,
    });
  });

  it('says why sharing is paused, and how to go on', () => {
    const byYou = messageOf(view({ kind: 'paused', by: 'you' }));
    const bySource = messageOf(view({ kind: 'paused', by: 'source' }));
    expect(byYou).toMatchObject({ title: 'Sharing is paused', actions: ['resume'] });
    expect(bySource).toMatchObject({ title: 'Sharing is paused', actions: ['resume'] });
    expect(bySource.text).not.toBe(byYou.text);
  });

  it('shows what comes next while a capture is let go of', () => {
    const pausing = view({ kind: 'suspending', op: 1, target: { kind: 'paused', by: 'you' } });
    expect(pausing).toMatchObject({ phrase: 'Pausing…', message: { title: 'Sharing is paused' } });
    const stopping = view({ kind: 'suspending', op: 1, target: { kind: 'idle' } });
    expect(stopping).toMatchObject({ phrase: 'Stopping…', message: { title: 'Share your screen' } });
  });

  it('waits for the picker of the browser', () => {
    expect(view({ kind: 'acquiring', op: 1, from: { kind: 'idle' } })).toMatchObject({
      phrase: 'Choosing a screen…', message: { busy: true, actions: [] },
    });
  });

  it('opens the room first, and says when the server does not answer', () => {
    const connecting: PresenterConnection = { kind: 'connecting' };
    expect(messageOf(view({ kind: 'idle' }, connecting, { signaling: 'connecting' }))).toMatchObject({
      title: 'Opening your room…', text: null, busy: true,
    });
    expect(messageOf(view({ kind: 'idle' }, connecting, { signaling: 'reconnecting' })).text)
      .toBe('Can’t reach the server. Trying again…');
  });

  it('sends whoever is on a phone to a computer', () => {
    expect(messageOf(view({ kind: 'idle' }, connected, { canShare: false }))).toMatchObject({
      title: 'This browser can’t share a screen', actions: ['leave'],
    });
  });

  it.each([
    ['closed', 'This room has ended'],
    ['expired', 'This room’s time is up'],
  ] as const)('says only that the room is over, and why (%s)', (reason, title) => {
    expect(view({ kind: 'ended', reason }, { kind: 'reconnecting', since: 0 })).toMatchObject({
      kind: 'away', message: { title, actions: ['leave'] },
    });
  });

  it.each([
    ['lost', 'Connection lost', ['retry', 'leave']],
    ['replaced', 'Your room moved to another tab', ['take-back', 'leave']],
    ['rate_limited', 'Too many tries', ['retry', 'leave']],
    ['unsupported_protocol_version', 'This page is out of date', ['reload', 'leave']],
    ['authentication_failed', 'This room is no longer open', ['leave']],
    ['room_expired', 'This room is no longer open', ['leave']],
    ['internal', 'Couldn’t open your room', ['retry', 'leave']],
  ] as const)('says what can be done after %s', (reason, title, actions) => {
    expect(view({ kind: 'idle' }, { kind: 'rejected', reason })).toMatchObject({
      kind: 'away', message: { title, actions },
    });
  });
});
