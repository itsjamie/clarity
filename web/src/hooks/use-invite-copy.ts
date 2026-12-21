import { useEffect, useReducer } from 'react';
import { inviteCopyTransition } from './invite-copy-machine';

export function useInviteCopy() {
  const [copy, dispatch] = useReducer(inviteCopyTransition, { kind: 'idle' });

  useEffect(() => {
    if (copy.kind !== 'copied') return;
    const timer = window.setTimeout(() => dispatch({ kind: 'reset', request: copy.request }), 2_000);
    return () => window.clearTimeout(timer);
  }, [copy]);

  async function write(value: string) {
    const request = Symbol();
    dispatch({ kind: 'start', request });
    try {
      await navigator.clipboard.writeText(value);
      dispatch({ kind: 'success', request });
    } catch {
      dispatch({ kind: 'blocked', request });
    }
  }

  function dismiss() {
    if (copy.kind !== 'idle') dispatch({ kind: 'reset', request: copy.request });
  }

  return { copy, write, dismiss };
}
