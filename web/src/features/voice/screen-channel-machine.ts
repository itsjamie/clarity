import type { ScreenEvent, ScreenUpload } from '@/generated/protocol';

/** Opening accepts one Welcome for this voice seat. Subsequent complete
 * updates replace both the catalog and upload permission. Close (including
 * an out-of-order message) is terminal. No media may outlive this seat. */
export type Channel =
  | { kind: 'opening' }
  | { kind: 'ready'; identity: string; update: Extract<ScreenEvent, { kind: 'update' }> }
  | { kind: 'closed' };

export function receive(state: Channel, event: ScreenEvent | { kind: 'close' }): Channel {
  if (state.kind === 'closed') return state;
  if (state.kind === 'opening' && event.kind === 'welcome') {
    return { kind: 'ready', identity: event.identity, update: { kind: 'update', screens: [], upload: { kind: 'off' } } };
  }
  if (state.kind === 'ready' && event.kind === 'update') return { ...state, update: event };
  return { kind: 'closed' };
}

/** A local Pause takes effect before the round trip. Neither an old
 * permission nor a delayed update may activate a later share. */
export function permission(state: Channel, local?: { id: string; paused: boolean }): ScreenUpload {
  if (state.kind !== 'ready' || !local) return { kind: 'off' };
  const { upload } = state.update;
  if (upload.kind === 'off' || upload.id !== local.id) return { kind: 'off' };
  return local.paused ? { kind: 'announced', id: local.id, paused: true } : upload;
}
