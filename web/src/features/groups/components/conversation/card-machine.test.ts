import { cardTransition, noCard, type CardPlace } from './card-machine';

const place = (code: string): CardPlace => ({ code, anchor: document.createElement('button'), origin: document.createElement('button'), keyboard: false });
const press = (place: CardPlace) => ({ kind: 'press', place } as const);

it('opens beside the place that was pressed, and closes on a second press there', () => {
  const mara = place('mara');
  const open = cardTransition(noCard, press(mara));
  expect(open).toEqual({ kind: 'open', ...mara });
  expect(cardTransition(open, press(mara))).toEqual({ kind: 'closed', code: 'mara' });
  expect(cardTransition({ kind: 'closed', code: 'mara' }, press(mara))).toEqual(open);
});

it('moves on to another place, also for the same person', () => {
  const open = cardTransition(noCard, press(place('mara')));
  for (const other of [place('dan'), place('mara')]) expect(cardTransition(open, press(other))).toEqual({ kind: 'open', ...other });
});

it('remembers whose card closed, and closes only an open one', () => {
  const closed = cardTransition(cardTransition(noCard, press(place('mara'))), { kind: 'close' });
  expect(closed).toEqual({ kind: 'closed', code: 'mara' });
  expect(cardTransition(closed, { kind: 'close' })).toBe(closed);
  expect(cardTransition(noCard, { kind: 'close' })).toBe(noCard);
});
