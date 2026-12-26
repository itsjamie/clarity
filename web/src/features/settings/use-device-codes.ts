import { useEffect, useState } from 'react';
import { checkPrimaryKey } from '@/features/groups/session/primary-key-machine';

/** The friend codes behind public keys, which is how people know a device. A
 * key is missing until its code is worked out. */
export function useDeviceCodes(keys: readonly string[]): ReadonlyMap<string, string> {
  const [codes, setCodes] = useState<ReadonlyMap<string, string>>(new Map());
  const missing = keys.filter(key => !codes.has(key)).join(' ');
  useEffect(() => {
    if (!missing) return;
    let gone = false;
    void Promise.all(missing.split(' ').map(async key => {
      const checked = await checkPrimaryKey(key);
      return [key, checked.kind === 'resolved' ? checked.code : key] as const;
    })).then(found => { if (!gone) setCodes(known => new Map([...known, ...found])); });
    return () => { gone = true; };
  }, [missing]);
  return codes;
}
