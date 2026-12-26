import { accountOf, parseAccount, selectAccount, storedAccount, type AccountSelection } from './account-machine';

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

it('manages an account once the server says so, and never stops by itself', () => {
  expect(selectAccount(linked, { kind: 'managed' })).toEqual(recovered);
  expect(selectAccount(recovered, { kind: 'managed' })).toBe(recovered);
  expect(selectAccount(own, { kind: 'managed' })).toBe(own);
});

it('restores every stored selection', () => {
  for (const selection of [own, linked, recovered]) expect(parseAccount(storedAccount(selection))).toEqual(selection);
  expect(parseAccount('')).toEqual(own);
});

it('acts as an account only once its key is known to be good', () => {
  const identity = { publicKey: 'device', code: 'clr-device' };
  const own = { kind: 'own' } as const;
  const linked = { kind: 'linked', primary: 'primary' } as const;
  expect(accountOf(undefined, own, { kind: 'checking' })).toEqual({ kind: 'none' });
  expect(accountOf(identity, own, { kind: 'checking' })).toEqual({ kind: 'own', ...identity });
  for (const kind of ['checking', 'invalid'] as const) {
    expect(accountOf(identity, linked, { kind })).toEqual({ kind, mode: 'linked', primary: 'primary', publicKey: 'device' });
  }
  expect(accountOf(identity, { ...linked, kind: 'recovered' }, { kind: 'resolved', code: 'clr-main' }))
    .toEqual({ kind: 'recovered', primary: 'primary', code: 'clr-main', publicKey: 'device' });
});
