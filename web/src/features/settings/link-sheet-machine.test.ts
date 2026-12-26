import { linkSheetTransition, waitingCode, type LinkSheet, type LinkSheetEvent } from './link-sheet-machine';

const first = Symbol('first');
const second = Symbol('second');
const laptop = { publicKey: 'laptop' };
const phone = { publicKey: 'phone', name: 'Pixel 9, Chrome' };
const code = { id: '0f1e', text: 'K7QM4RTX9P' };
const closed: LinkSheet = { kind: 'closed' };
const put: LinkSheet = { kind: 'closed', last: code };
const asking: LinkSheet = { kind: 'asking', ticket: first };
const showing: LinkSheet = { kind: 'showing', code };
const failed: LinkSheet = { kind: 'failed', problem: 'Try again.' };
const ended: LinkSheet = { kind: 'ended' };
const linked: LinkSheet = { kind: 'linked', device: phone };
const after = (state: LinkSheet, ...events: LinkSheetEvent[]) => events.reduce(linkSheetTransition, state);
const open: LinkSheetEvent = { kind: 'open', ticket: first };
const again: LinkSheetEvent = { kind: 'again', ticket: second };
const close: LinkSheetEvent = { kind: 'close' };
const issued = (ticket: symbol): LinkSheetEvent => ({ kind: 'issued', ticket, code });
const refused = (ticket: symbol): LinkSheetEvent => ({ kind: 'failed', ticket, problem: 'Try again.' });
const waits: LinkSheetEvent = { kind: 'listed', devices: [laptop], link: { id: code.id } };
const used: LinkSheetEvent = { kind: 'listed', devices: [laptop, phone], link: { id: code.id, usedBy: 'phone' } };
const over: LinkSheetEvent = { kind: 'listed', devices: [laptop] };
const newer: LinkSheetEvent = { kind: 'listed', devices: [laptop], link: { id: '2d3c' } };

it('asks for a code and shows only the answer to that', () => {
  expect(after(closed, open)).toEqual(asking);
  expect(after(asking, issued(second))).toBe(asking);
  expect(after(asking, issued(first))).toEqual(showing);
  for (const state of [closed, showing, failed, ended, linked]) expect(after(state, issued(first))).toBe(state);
  for (const state of [asking, showing, failed, ended, linked]) expect(after(state, open)).toBe(state);
});

it('says why there is no code, and asks once more', () => {
  expect(after(asking, refused(second))).toBe(asking);
  expect(after(asking, refused(first))).toEqual(failed);
  const asked = after(failed, again);
  expect(asked).toEqual({ kind: 'asking', ticket: second });
  // The first request may still get its answer.
  expect(after(asked, issued(first), refused(first))).toBe(asked);
  for (const state of [closed, showing, ended, linked]) expect(after(state, refused(first))).toBe(state);
});

it('asks for one code at a time, and for none while one works', () => {
  for (const state of [closed, put, asking, showing, linked]) expect(after(state, again)).toBe(state);
});

it('shows the same code when the sheet opens again while it works', () => {
  expect(after(showing, close)).toEqual(put);
  expect(after(put, waits)).toBe(put);
  expect(after(put, open)).toEqual(showing);
  expect(after(put, close)).toBe(put);
  for (const state of [asking, failed, ended, linked]) expect(after(state, close)).toEqual(closed);
});

it.each([['a device used', used], ['is over', over], ['a newer one replaced', newer]])('asks for a new code after one that %s while the sheet was closed', (_, listed) => {
  expect(after(put, listed)).toEqual(closed);
  expect(after(put, listed, open)).toEqual(asking);
});

it('names the device that used the code, whether it was there before or not', () => {
  expect(after(showing, waits)).toBe(showing);
  expect(after(showing, used)).toEqual(linked);
  expect(after(showing, { kind: 'listed', devices: [], link: { id: code.id, usedBy: 'phone' } })).toEqual({ kind: 'linked', device: { publicKey: 'phone' } });
});

it.each([['over', over], ['replaced by a newer one', newer]])('ends a code that is %s', (_, listed) => {
  expect(after(showing, listed)).toEqual(ended);
  expect(after(ended, again)).toEqual({ kind: 'asking', ticket: second });
});

it('says nothing about a code when it has none', () => {
  for (const state of [closed, asking, failed, ended, linked]) for (const event of [waits, used, over, newer]) expect(after(state, event)).toBe(state);
});

it('waits for a device as long as there is a code, also behind a closed sheet', () => {
  expect([showing, put].map(waitingCode)).toEqual([code, code]);
  for (const state of [closed, asking, failed, ended, linked]) expect(waitingCode(state)).toBeUndefined();
});
