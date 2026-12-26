import type { GroupResult } from '@/generated/protocol';
import { ASK, deviceLinkTransition, REDEEM, type DeviceLink, type DeviceLinkEvent } from './device-link-machine';

const walk = (...events: DeviceLinkEvent[]) => events.reduce(deviceLinkTransition, { kind: 'challenge' } as DeviceLink);
const answer = (requestId: number, result: GroupResult, links?: boolean): DeviceLinkEvent =>
  ({ kind: 'response', response: { requestId, result, ...(links !== undefined && { links }) } });
const refused: GroupResult = { type: 'error', error: 'forbidden' };
const roster: GroupResult = { type: 'ok', reply: { type: 'snapshot', groups: [] } };
const linked: GroupResult = { type: 'ok', reply: { type: 'deviceLinked', publicKey: 'primary', name: 'Mara' } };
const stop = { kind: 'stop' } as const;

const proven = [{ kind: 'challenge' }, { kind: 'signed' }, { kind: 'authenticated' }] as const;
const known = [...proven, answer(ASK, roster, true)];
const offline = { kind: 'failed', outcome: { kind: 'unsent', reason: 'offline' } };

it('proves who this is, then asks, and only then sends the code', () => {
  expect(walk(proven[0])).toEqual({ kind: 'signing' });
  expect(walk(proven[0], proven[1])).toEqual({ kind: 'authenticating' });
  expect(walk(...proven)).toEqual({ kind: 'asking' });
  expect(walk(...known)).toEqual({ kind: 'redeeming' });
  expect(walk(...known, answer(REDEEM, linked, true))).toEqual({ kind: 'linked', publicKey: 'primary', name: 'Mara' });
});

it('goes on for a device whose own groups are refused', () => {
  expect(walk(...proven, answer(ASK, refused, true))).toEqual({ kind: 'redeeming' });
});

it('never sends the code to a server that does not know links', () => {
  for (const result of [roster, refused]) {
    for (const links of [undefined, false]) {
      expect(walk(...proven, answer(ASK, result, links))).toEqual({ kind: 'failed', outcome: { kind: 'unsent', reason: 'outdated' } });
    }
  }
});

it('links only on the answer to the code', () => {
  expect(walk(...known, answer(REDEEM, { type: 'error', error: 'invalidInvite' }, true)))
    .toEqual({ kind: 'failed', outcome: { kind: 'refused', error: 'invalidInvite' } });
  expect(walk(...known, answer(REDEEM, { type: 'ok', reply: { type: 'deviceLinked', publicKey: 'primary' } }, true)))
    .toEqual({ kind: 'linked', publicKey: 'primary' });
  for (const wrong of [answer(REDEEM, roster, true), answer(ASK, linked, true), answer(0, linked)]) {
    expect(walk(...known, wrong)).toEqual({ kind: 'failed', outcome: { kind: 'unconfirmed' } });
  }
  expect(walk(...proven, answer(REDEEM, linked, true))).toEqual(offline);
});

it('tells a code that was lost on the way from one that never left', () => {
  for (let steps = 0; steps <= proven.length; steps++) expect(walk(...proven.slice(0, steps), stop)).toEqual(offline);
  expect(walk(...known, stop)).toEqual({ kind: 'failed', outcome: { kind: 'unconfirmed' } });
});

it('stops at a frame that comes out of turn', () => {
  expect(walk({ kind: 'authenticated' })).toEqual(offline);
  expect(walk(proven[0], proven[0])).toEqual(offline);
  expect(walk(answer(ASK, roster, true))).toEqual(offline);
});

it('changes nothing after the end, so a late signature sends nothing', () => {
  const ended = [walk(proven[0], stop), walk(...known, answer(REDEEM, linked, true))];
  for (const state of ended) for (const event of [...known, answer(REDEEM, linked, true), stop]) expect(deviceLinkTransition(state, event)).toBe(state);
});
