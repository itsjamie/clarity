import { parseAccount, selectAccount, storedAccount, type AccountSelection } from './account-machine';

const primary = 'A'.repeat(43) + '=';
const own = { kind: 'own' } as const;
const linked: AccountSelection = { kind: 'linked', primary };
const recovered: AccountSelection = { kind: 'recovered', primary };

it('moves between accounts and ignores an invalid key', () => {
  for (const from of [own, linked, recovered]) {
    for (const to of [own, linked, recovered]) expect(selectAccount(from, to)).toBe(to);
    for (const bad of ['', 'short', primary + '=', ' ' + primary]) {
      expect(selectAccount(from, { kind: 'linked', primary: bad })).toBe(from);
    }
  }
});

it('restores every stored selection', () => {
  for (const selection of [own, linked, recovered]) expect(parseAccount(storedAccount(selection))).toEqual(selection);
  expect(parseAccount('')).toEqual(own);
});
