/** Own uses this device's account. Linked acts for a primary key that
 * authorized this device, and recovered for one a recovery code moved here.
 * Selecting a valid key replaces any choice, and own is always available. An
 * invalid key changes nothing. No terminal states. Only storage uses text. */
export type AccountSelection = { kind: 'own' } | { kind: 'linked' | 'recovered'; primary: string };

export function selectAccount(state: AccountSelection, event: AccountSelection): AccountSelection {
  return event.kind === 'own' || /^[A-Za-z0-9+/]{43}=$/u.test(event.primary) ? event : state;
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
