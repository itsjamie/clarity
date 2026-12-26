/** What this app needs of `localStorage` and `sessionStorage`. */
export type BrowserStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

function inMemory(): BrowserStorage {
  const kept = new Map<string, string>();
  return {
    getItem: (key) => kept.get(key) ?? null,
    setItem: (key, value) => void kept.set(key, value),
    removeItem: (key) => void kept.delete(key),
  };
}

const standIns = { localStorage: inMemory(), sessionStorage: inMemory() };

/**
 * The storage of this browser, or a stand-in that lasts as long as the page.
 * Where someone blocks site data, even a look at `window.localStorage` throws,
 * and the browser inside another app may have none.
 */
export function browserStorage(name: keyof typeof standIns): BrowserStorage {
  try {
    return window[name] ?? standIns[name];
  } catch {
    return standIns[name];
  }
}
