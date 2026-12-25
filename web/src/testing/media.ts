/** jsdom has no media queries. None match until a test says which ones do. */
const matching = new Set<string>();
const listeners = new Set<() => void>();

window.matchMedia = query => ({
  get matches() { return matching.has(query); },
  media: query,
  addEventListener: (_: string, listener: () => void) => listeners.add(listener),
  removeEventListener: (_: string, listener: () => void) => listeners.delete(listener),
}) as unknown as MediaQueryList;

export const PHONE = '(max-width: 759px), (max-width: 1023px) and (max-height: 499px) and (pointer: coarse)';
export const WIDE = '(min-width: 1200px)';
export const TOUCH = '(pointer: coarse)';

/** Makes this a browser that can share its screen, until the end of the test. */
export function allowScreenSharing(getDisplayMedia = vi.fn()) {
  Object.defineProperty(navigator, 'mediaDevices', { configurable: true, value: { getDisplayMedia } });
  Object.defineProperty(window, 'isSecureContext', { configurable: true, value: true });
  Object.defineProperty(window, 'RTCPeerConnection', { configurable: true, value: class {} });
  onTestFinished(() => {
    Reflect.deleteProperty(navigator, 'mediaDevices');
    Reflect.deleteProperty(window, 'isSecureContext');
    Reflect.deleteProperty(window, 'RTCPeerConnection');
  });
}

/** Makes exactly these queries match, until the end of the test. */
export function setMedia(...queries: string[]) {
  matching.clear();
  queries.forEach(query => matching.add(query));
  listeners.forEach(listener => listener());
}
