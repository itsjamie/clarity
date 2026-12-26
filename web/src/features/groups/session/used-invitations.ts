const KEY = 'clarity:groups:used-invitations';
const KEPT = 20;

/** Which group a used invitation led into. Only a digest of its code is kept,
 * so nothing here opens anything. */
interface Used { digest: string; groupId: string }

async function digestOf(code: string) {
  const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(code));
  return Array.from(new Uint8Array(bytes), byte => byte.toString(16).padStart(2, '0')).join('');
}

function used(): Used[] {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    return Array.isArray(kept) ? kept.filter((item: Partial<Used> | null): item is Used => typeof item?.digest === 'string' && typeof item.groupId === 'string') : [];
  } catch {
    return [];
  }
}

/** People come back with the link that let them in, because it is still in
 * their messages. This tells later where it led. */
export async function rememberInvitation(code: string, groupId: string) {
  try {
    const digest = await digestOf(code);
    localStorage.setItem(KEY, JSON.stringify([{ digest, groupId }, ...used().filter(item => item.digest !== digest)].slice(0, KEPT)));
  } catch { /* Without storage the link says that it no longer works. */ }
}

/** The group that this browser joined with the code. */
export async function recallInvitation(code: string): Promise<string | undefined> {
  const kept = used();
  if (kept.length === 0) return undefined;
  const digest = await digestOf(code);
  return kept.find(item => item.digest === digest)?.groupId;
}
