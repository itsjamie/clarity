import { parseAppLink, type AppLink } from '@/lib/rooms/app-link';
import type { CaptureMode } from '@/lib/webrtc/profiles';
import { browserStorage, type BrowserStorage } from './browser-storage';

export const storageKeys = {
  presenterExpiry: (roomId: string) => `clarity:room:${roomId}:presenter-expiry`,
  presenterSecret: (roomId: string) => `clarity:room:${roomId}:presenter-secret`,
  viewerSecret: (roomId: string) => `clarity:room:${roomId}:viewer-secret`,
  viewerUrl: (roomId: string) => `clarity:room:${roomId}:viewer-url`,
  captureMode: (roomId: string) => `clarity:room:${roomId}:capture-mode`,
  resumeToken: (roomId: string, role: 'presenter' | 'viewer') =>
    `clarity:room:${roomId}:${role}:resume-token`,
  linkCode: (kind: AppLink['kind']) => `clarity:link:${kind}`,
  syntheticCapture: 'clarity:test:synthetic-capture',
} as const;

export interface PresenterCredentials {
  presenterSecret: string;
  viewerUrl: string;
}

/**
 * Persists presenter credentials in localStorage (keyed by room) so the
 * presenter can rejoin an open room from a new tab, and mirrors them into
 * sessionStorage for the current tab.
 */
export function storePresenterCredentials(
  roomId: string,
  credentials: PresenterCredentials,
  lifetimeSeconds: number,
): void {
  const expiry = String(Date.now() + lifetimeSeconds * 1000);
  for (const storage of credentialStorages()) {
    storage.setItem(storageKeys.presenterExpiry(roomId), expiry);
    storage.setItem(storageKeys.presenterSecret(roomId), credentials.presenterSecret);
    storage.setItem(storageKeys.viewerUrl(roomId), credentials.viewerUrl);
  }
}

export function loadPresenterCredentials(roomId: string): PresenterCredentials | null {
  for (const storage of credentialStorages()) {
    const expiry = storage.getItem(storageKeys.presenterExpiry(roomId));
    if (expiry !== null && Number(expiry) <= Date.now()) {
      clearPresenterCredentials(roomId);
      return null;
    }
    const presenterSecret = storage.getItem(storageKeys.presenterSecret(roomId));
    const viewerUrl = storage.getItem(storageKeys.viewerUrl(roomId));
    if (presenterSecret && viewerUrl) return { presenterSecret, viewerUrl };
  }
  return null;
}

/** Forgets a room's presenter credentials everywhere (room closed or expired). */
export function clearPresenterCredentials(roomId: string): void {
  for (const storage of credentialStorages()) {
    storage.removeItem(storageKeys.presenterExpiry(roomId));
    storage.removeItem(storageKeys.resumeToken(roomId, 'presenter'));
    storage.removeItem(storageKeys.presenterSecret(roomId));
    storage.removeItem(storageKeys.viewerUrl(roomId));
    storage.removeItem(storageKeys.captureMode(roomId));
  }
}

/** Clean up after a tab closed before expiry. Give older entries with no
 * recorded deadline one maximum room lifetime to preserve existing rejoins. */
export function sweepPresenterCredentials(): void {
  for (const storage of credentialStorages()) {
    for (const key of Object.keys(storage)) {
      const id = /^clarity:room:([^:]+):presenter-secret$/.exec(key)?.[1];
      if (!id) continue;
      const expiry = storage.getItem(storageKeys.presenterExpiry(id));
      if (expiry === null) {
        storage.setItem(storageKeys.presenterExpiry(id), String(Date.now() + 8 * 3600_000));
      } else if (Number(expiry) <= Date.now()) {
        clearPresenterCredentials(id);
      }
    }
  }
}

/**
 * Remembers the capture profile chosen when the room was created so the
 * presenter session starts with it, even after a rejoin from another tab.
 */
export function storeRoomCaptureMode(roomId: string, mode: CaptureMode): void {
  for (const storage of credentialStorages()) {
    storage.setItem(storageKeys.captureMode(roomId), mode);
  }
}

export function loadRoomCaptureMode(roomId: string): CaptureMode | null {
  for (const storage of credentialStorages()) {
    const mode = storage.getItem(storageKeys.captureMode(roomId));
    if (mode === 'text' || mode === 'motion') return mode;
  }
  return null;
}

function credentialStorages(): BrowserStorage[] {
  return [browserStorage('sessionStorage'), browserStorage('localStorage')];
}

export function takeInviteSecret(
  roomId: string,
  location: Pick<Location, 'hash' | 'pathname' | 'search'> = window.location,
  storage: Pick<Storage, 'getItem' | 'setItem'> = browserStorage('sessionStorage'),
  history: Pick<History, 'replaceState'> = window.history,
): string | null {
  const key = storageKeys.viewerSecret(roomId);
  const fragment = location.hash.startsWith('#')
    ? decodeURIComponent(location.hash.slice(1))
    : '';
  if (fragment) {
    storage.setItem(key, fragment);
    history.replaceState(null, '', `${location.pathname}${location.search}`);
    return fragment;
  }
  return storage.getItem(key);
}

/**
 * The code of the link that opened `/join` or `/link`, taken out of the address
 * bar. It stays with this tab until it is used, so a reload still has it, and so
 * does a phone that dropped the page while someone looked at another app. An
 * address with something else behind the `#` replaces it with nothing.
 */
export function takeLinkCode(
  kind: AppLink['kind'],
  location: Pick<Location, 'hash' | 'origin' | 'pathname'> = window.location,
  history: Pick<History, 'replaceState' | 'state'> = window.history,
): string | null {
  if (location.hash.length > 1) {
    const link = parseAppLink(location.origin + location.pathname + location.hash);
    history.replaceState(history.state, '', location.pathname);
    if (link?.kind === kind) keepLinkCode(link);
    else forgetLinkCode(kind);
  }
  return browserStorage('sessionStorage').getItem(storageKeys.linkCode(kind));
}

/** Hands a pasted code to the page for it, without an address that shows it. */
export function keepLinkCode({ kind, code }: Pick<AppLink, 'kind' | 'code'>): void {
  browserStorage('sessionStorage').setItem(storageKeys.linkCode(kind), code);
}

export function forgetLinkCode(kind: AppLink['kind']): void {
  browserStorage('sessionStorage').removeItem(storageKeys.linkCode(kind));
}
