import {
  LIMIT_SETTLED,
  shownLimit,
  viewerLimitTransition,
  type ViewerLimitChange,
  type ViewerLimitEvent,
} from './viewer-limit-machine';

describe('viewer limit machine', () => {
  const sending = run({ type: 'SENT', requestId: 'limit-1', limit: 6 });

  it('shows what was picked until the room confirms it', () => {
    expect(sending).toEqual({ kind: 'sending', requestId: 'limit-1', limit: 6 });
    // A snapshot that arrives meanwhile still has the old limit.
    expect(shownLimit(sending, 4)).toBe(6);
    const settled = viewerLimitTransition(sending, { type: 'ACKNOWLEDGED', requestId: 'limit-1' });
    expect(settled).toBe(LIMIT_SETTLED);
    expect(shownLimit(settled, 6)).toBe(6);
  });

  it('goes back to the room limit and says why when a change fails', () => {
    const failed = viewerLimitTransition(sending, { type: 'FAILED', requestId: 'limit-1', reason: 'invalid_capacity' });
    expect(failed).toEqual({ kind: 'failed', reason: 'invalid_capacity' });
    expect(shownLimit(failed, 4)).toBe(4);
    expect(viewerLimitTransition(failed, { type: 'SENT', requestId: 'limit-2', limit: 3 }))
      .toEqual({ kind: 'sending', requestId: 'limit-2', limit: 3 });
  });

  it('reports a change that could not be sent', () => {
    expect(run({ type: 'UNSENT' })).toEqual({ kind: 'failed', reason: 'not-connected' });
  });

  it('follows the latest choice, not the reply to an earlier one', () => {
    const changed = viewerLimitTransition(sending, { type: 'SENT', requestId: 'limit-2', limit: 8 });
    expect(viewerLimitTransition(changed, { type: 'ACKNOWLEDGED', requestId: 'limit-1' })).toBe(changed);
    expect(viewerLimitTransition(changed, { type: 'FAILED', requestId: 'limit-1', reason: 'internal' })).toBe(changed);
    expect(viewerLimitTransition(LIMIT_SETTLED, { type: 'ACKNOWLEDGED', requestId: 'limit-1' })).toBe(LIMIT_SETTLED);
  });

  it('trusts the room again after a new authentication', () => {
    expect(viewerLimitTransition(sending, { type: 'AUTH_SUCCEEDED' })).toBe(LIMIT_SETTLED);
    const failed = run({ type: 'UNSENT' });
    expect(viewerLimitTransition(failed, { type: 'AUTH_SUCCEEDED' })).toBe(failed);
  });
});

function run(...events: ViewerLimitEvent[]): ViewerLimitChange {
  return events.reduce(viewerLimitTransition, LIMIT_SETTLED);
}
