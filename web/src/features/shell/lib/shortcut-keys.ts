/** The app-wide shortcuts that `useGlobalHotkeys` binds, in the words of the
 * kit, which shows them the way this keyboard names its keys. */
const KEYS = { palette: 'Ctrl K', 'create-room': 'Ctrl N', 'add-friend': 'Ctrl Shift A', settings: 'Ctrl ,' } as const;

const APP_DISPLAY_MODES = ['standalone', 'minimal-ui', 'window-controls-overlay'];

/** Running as an installed app window. In a browser tab, Chrome, Edge and
 * Firefox keep Ctrl+N for a new window and never deliver it to the page. */
export function inAppWindow() {
  return APP_DISPLAY_MODES.some(mode => window.matchMedia(`(display-mode: ${mode})`).matches);
}

/** The keys of a shortcut, or nothing when the browser does not deliver them,
 * so a hint never promises a key that cannot work. */
export function shortcutKeys(shortcut: keyof typeof KEYS, appWindow = inAppWindow()): string | undefined {
  return shortcut === 'create-room' && !appWindow ? undefined : KEYS[shortcut];
}
