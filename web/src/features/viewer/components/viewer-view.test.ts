import type { ViewerPhase } from '../session/viewer-machine';
import { isLive, viewerView, type StageMessage } from './viewer-view';

type Admitted = Extract<ViewerPhase, { kind: 'admitted' }>;

const LIVE: Admitted = {
  kind: 'admitted', media: 'connected', presenter: 'online', sharing: 'live', reconnecting: false,
};

function message(phase: ViewerPhase, picture: 'waiting' | 'held' | 'showing' = 'waiting', host: string | null = null): StageMessage {
  const view = viewerView(phase, picture, host);
  if (view.kind !== 'message') throw new Error(`Expected a message, not ${view.kind}.`);
  return view.message;
}

describe('viewer view', () => {
  it('is live only while the picture moves and nothing is wrong', () => {
    expect(isLive(viewerView(LIVE, 'showing', null))).toBe(true);
    const wrong: [Admitted, 'waiting' | 'held' | 'showing'][] = [
      [LIVE, 'waiting'],
      [LIVE, 'held'],
      [{ ...LIVE, reconnecting: true }, 'showing'],
      [{ ...LIVE, presenter: 'offline' }, 'showing'],
      [{ ...LIVE, media: 'recovering' }, 'showing'],
      [{ ...LIVE, media: 'negotiating' }, 'showing'],
      [{ ...LIVE, sharing: 'paused' }, 'showing'],
      [{ ...LIVE, sharing: 'idle' }, 'showing'],
    ];
    for (const [phase, picture] of wrong) expect(isLive(viewerView(phase, picture, null))).toBe(false);
  });

  it('keeps the picture and names the trouble when only the server is out of reach', () => {
    expect(viewerView({ ...LIVE, reconnecting: true }, 'showing', null)).toEqual({
      kind: 'picture', trouble: 'Can’t reach the server. Trying again… You can keep watching.',
    });
    expect(viewerView({ ...LIVE, presenter: 'offline' }, 'showing', 'Mara')).toEqual({
      kind: 'picture', trouble: 'Mara is reconnecting. You can keep watching.',
    });
  });

  it('never promises a picture that is not moving', () => {
    for (const phase of [
      { ...LIVE, media: 'recovering', reconnecting: true },
      { ...LIVE, sharing: 'paused', reconnecting: true },
      { ...LIVE, sharing: 'idle', reconnecting: true },
    ] satisfies Admitted[]) {
      expect(message(phase, 'showing')).toMatchObject({ text: 'Can’t reach the server. Trying again…', action: null });
    }
    expect(message({ ...LIVE, reconnecting: true })).toMatchObject({ title: 'Waiting for the picture…' });
  });

  it('gives one reason for a still stage, the one that explains the others', () => {
    expect(message({ ...LIVE, media: 'recovering', presenter: 'offline' }, 'showing', 'Mara').title).toBe('Mara is away');
    expect(message({ ...LIVE, sharing: 'paused', presenter: 'offline' }).title).toBe('The presenter is away');
    expect(message({ ...LIVE, media: 'recovering', sharing: 'paused' }).title).toBe('Reconnecting…');
    expect(message({ ...LIVE, sharing: 'paused', media: 'negotiating' }, 'showing').title).toBe('Sharing is paused');
    expect(message({ ...LIVE, sharing: 'idle', media: 'awaiting-offer' }).title).toBe('Waiting for the presenter to share');
  });

  it('offers a retry only while one can reach the presenter', () => {
    const lost: Admitted = { ...LIVE, media: 'recovering' };
    expect(message(lost, 'showing').action).toEqual({ kind: 'reconnect', label: 'Try again' });
    expect(message({ ...lost, reconnecting: true }, 'showing').action).toBeNull();
    expect(message({ ...lost, presenter: 'offline' }, 'showing').action).toBeNull();
  });

  it('asks for the press a browser needs, even while the server is away', () => {
    expect(message(LIVE, 'held').action).toEqual({ kind: 'watch', label: 'Watch' });
    expect(message({ ...LIVE, reconnecting: true }, 'held').action).toEqual({ kind: 'watch', label: 'Watch' });
  });

  it('can always be given up on the way in', () => {
    const joining: ViewerPhase = { kind: 'joining', retrying: false, friendsOnly: false };
    expect(message(joining)).toMatchObject({ busy: true, text: null, action: { kind: 'cancel' } });
    expect(message({ ...joining, retrying: true }).text).toBe('Can’t reach the server. Trying again…');
    const pending: ViewerPhase = { kind: 'pending', sharing: 'idle', reconnecting: false };
    expect(message(pending, 'waiting', 'Mara')).toMatchObject({
      title: 'Waiting to be let in', text: 'Mara has your request.', action: { kind: 'cancel' },
    });
    expect(message({ ...pending, reconnecting: true }).text).toBe('Can’t reach the server. Trying again…');
  });

  it('says how it ended, and offers another try only where that can work', () => {
    const ended = (reason: 'rejected' | 'request-expired' | 'kicked' | 'room-ended' | 'room-expired') =>
      message({ kind: 'ended', reason });
    expect(ended('rejected')).toMatchObject({ title: 'You weren’t let in', action: null });
    expect(ended('request-expired').action).toEqual({ kind: 'rejoin', label: 'Ask again' });
    expect(ended('kicked')).toMatchObject({ title: 'You were removed', action: null });
    expect(ended('room-ended')).toMatchObject({ title: 'This room has ended', action: null });
    expect(ended('room-expired').action).toBeNull();
  });

  it('explains every way in that failed', () => {
    const failed = (failure: Extract<ViewerPhase, { reason: 'failed' }>['failure']) =>
      message({ kind: 'ended', reason: 'failed', failure });
    expect(failed('lost').action?.kind).toBe('rejoin');
    expect(failed('room_full').title).toBe('This room is full');
    expect(failed('pending_viewer_limit_reached').action?.kind).toBe('rejoin');
    expect(failed('rate_limited').action?.kind).toBe('rejoin');
    expect(failed('unsupported').action).toBeNull();
    expect(failed('friends-only').action?.kind).toBe('set-up');
    expect(failed('not-on-list').action?.kind).toBe('copy-friend-code');
    expect(failed('unsupported_protocol_version').action?.kind).toBe('reload');
    expect(failed('authentication_failed')).toMatchObject({ title: 'This link doesn’t work', action: null });
    expect(failed('internal').action?.kind).toBe('rejoin');
  });
});
