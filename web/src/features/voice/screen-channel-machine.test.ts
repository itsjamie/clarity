import { expect, it } from 'vitest';
import { permission, receive, type Channel } from './screen-channel-machine';

const opening: Channel = { kind: 'opening' };
const welcome = { kind: 'welcome', identity: 'seat' } as const;
const ready = receive(opening, welcome);
const update = { kind: 'update' as const, screens: [], upload: { kind: 'sending' as const, id: 'first' } };
const source = { id: 'first', paused: false };

it('starts with an empty catalog and accepts updates only after one Welcome', () => {
  expect(ready).toEqual({ kind: 'ready', identity: 'seat',
    update: { kind: 'update', screens: [], upload: { kind: 'off' } } });
  expect(receive(ready, update)).toEqual({ ...ready, update });
  expect(receive(opening, update)).toEqual({ kind: 'closed' });
  expect(receive(ready, welcome)).toEqual({ kind: 'closed' });
  for (const state of [opening, ready, receive(ready, update)]) {
    const closed = receive(state, { kind: 'close' });
    expect(closed).toEqual({ kind: 'closed' });
    expect(receive(closed, welcome)).toBe(closed);
    expect(receive(closed, update)).toBe(closed);
    expect(permission(closed, source)).toEqual({ kind: 'off' });
  }
});

it('revokes immediately on local pause, withdrawal, replacement or the last Stop', () => {
  const watched = receive(ready, update);
  expect(permission(ready, source)).toEqual({ kind: 'off' });
  expect(permission(watched, source)).toEqual(update.upload);
  expect(permission(watched, { ...source, paused: true })).toEqual({ kind: 'announced', id: 'first', paused: true });
  expect(permission(watched)).toEqual({ kind: 'off' });
  expect(permission(watched, { ...source, id: 'next' })).toEqual({ kind: 'off' });
  const idle = { kind: 'announced' as const, id: 'first', paused: false };
  expect(permission(receive(watched, { ...update, upload: idle }), source)).toEqual(idle);
  expect(permission(receive(watched, { ...update, upload: { kind: 'off' } }), source)).toEqual({ kind: 'off' });
});
