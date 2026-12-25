import type { PrimaryKey } from './primary-key-machine';

/** Own uses this device's account. Linked acts for a primary key that
 * authorized this device, and recovered for one a recovery code moved here.
 * Selecting a valid key replaces any choice, and own is always available. An
 * invalid key changes nothing. Managed turns linked into recovered. The server
 * lists the devices of an account only for the one that manages it, so someone
 * who enters the key by hand, because recovering was cut off, has it back. No
 * terminal states. Only storage uses text. */
export type AccountSelection = { kind: 'own' } | { kind: 'linked' | 'recovered'; primary: string };

export function selectAccount(state: AccountSelection, event: AccountSelection | { kind: 'managed' }): AccountSelection {
  if (event.kind === 'managed') return state.kind === 'linked' ? { kind: 'recovered', primary: state.primary } : state;
  return event.kind === 'own' || isDeviceKey(event.primary) ? event : state;
}

/** Whether this can be the public key of a device. */
export function isDeviceKey(text: string) {
  return /^[A-Za-z0-9+/]{43}=$/u.test(text);
}

const recoveredPrefix = 'recovered:';

export function parseAccount(stored: string | null): AccountSelection {
  if (!stored) return { kind: 'own' };
  return stored.startsWith(recoveredPrefix)
    ? { kind: 'recovered', primary: stored.slice(recoveredPrefix.length) } : { kind: 'linked', primary: stored };
}

/** Null means nothing to store. */
export function storedAccount(selection: AccountSelection) {
  if (selection.kind === 'own') return null;
  return (selection.kind === 'recovered' ? recoveredPrefix : '') + selection.primary;
}

/** This device's own identity. */
export interface LocalIdentity { publicKey: string; code: string }

/** The account that groups act as, derived from the identity, the selection and
 * the check of a selected primary key. Only one with a code can connect. The
 * code and the key of this device never change with the selection. */
export type Account =
  | { kind: 'none' }
  | { kind: 'checking' | 'invalid'; mode: 'linked' | 'recovered'; primary: string; publicKey: string }
  | { kind: 'own'; code: string; publicKey: string }
  | { kind: 'linked' | 'recovered'; code: string; primary: string; publicKey: string };

export function accountOf(identity: LocalIdentity | undefined, selection: AccountSelection, key: PrimaryKey): Account {
  if (!identity) return { kind: 'none' };
  const { publicKey, code } = identity;
  if (selection.kind === 'own') return { kind: 'own', code, publicKey };
  const { kind: mode, primary } = selection;
  return key.kind === 'resolved' ? { kind: mode, code: key.code, primary, publicKey }
    : { kind: key.kind, mode, primary, publicKey };
}
