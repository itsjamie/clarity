/** The app-wide shortcuts `useGlobalHotkeys` binds. */
export type Shortcut = 'palette' | 'create-room' | 'add-friend' | 'settings';

export interface ShortcutPlatform {
  /** Apple platforms label the modifier ⌘; every other one spells out Ctrl. */
  apple: boolean;
  /**
   * Running as an installed app window. In a browser tab, Chrome, Edge, and
   * Firefox reserve Ctrl+N (⌘N on macOS) for "New window" and never deliver
   * it to the page; an app window passes it through.
   */
  appWindow: boolean;
}

const APP_DISPLAY_MODES = ['standalone', 'minimal-ui', 'window-controls-overlay'];

export function detectShortcutPlatform(): ShortcutPlatform {
  const navigator = globalThis.navigator as
    | (Navigator & { userAgentData?: { platform?: string } })
    | undefined;
  const platform =
    navigator?.userAgentData?.platform || navigator?.platform || navigator?.userAgent || '';
  const canMatch = typeof window !== 'undefined' && typeof window.matchMedia === 'function';
  return {
    apple: /mac|iphone|ipad|ipod/iu.test(platform),
    appWindow:
      canMatch &&
      APP_DISPLAY_MODES.some((mode) => window.matchMedia(`(display-mode: ${mode})`).matches),
  };
}

/**
 * The label for a shortcut on this platform, or `null` when the browser will
 * not deliver it, so a hint never promises a key that cannot work. The
 * create-room binding stays registered for app windows.
 */
export function shortcutHint(
  shortcut: Shortcut,
  platform: ShortcutPlatform = detectShortcutPlatform(),
): string | null {
  const keys = platform.apple
    ? { palette: '⌘K', 'create-room': '⌘N', 'add-friend': '⌘⇧A', settings: '⌘,' }
    : { palette: 'Ctrl+K', 'create-room': 'Ctrl+N', 'add-friend': 'Ctrl+Shift+A', settings: 'Ctrl+,' };
  if (shortcut === 'create-room' && !platform.appWindow) return null;
  return keys[shortcut];
}
