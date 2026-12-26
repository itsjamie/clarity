import { friendCodeForPublicKey } from '@/lib/identity/friend-code';

/** Checking hashes the selected primary key. It ends in resolved with the
 * account's friend code, or invalid. Both are terminal. Another key mounts a
 * new check, so an earlier result can never belong to it. */
export type PrimaryKey = { kind: 'checking' } | Checked;
type Checked = { kind: 'invalid' } | { kind: 'resolved'; code: string };

export function primaryKeyTransition(state: PrimaryKey, result: Checked): PrimaryKey {
  return state.kind === 'checking' ? result : state;
}

export async function checkPrimaryKey(primary: string,
  toCode: (key: Uint8Array<ArrayBuffer>) => Promise<string> = friendCodeForPublicKey): Promise<Checked> {
  try {
    const bytes = Uint8Array.from(atob(primary), c => c.charCodeAt(0));
    if (bytes.length !== 32 || btoa(atob(primary)) !== primary) return { kind: 'invalid' };
    return { kind: 'resolved', code: await toCode(bytes) };
  } catch {
    return { kind: 'invalid' };
  }
}
