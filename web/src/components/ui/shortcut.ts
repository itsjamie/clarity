const APPLE = /mac|iphone|ipad/iu;
const APPLE_KEYS: Record<string, string> = { Ctrl: '⌘', Shift: '⇧', Alt: '⌥' };
const ARIA_KEYS: Record<string, string> = { Ctrl: 'Control', Up: 'ArrowUp', Down: 'ArrowDown', Esc: 'Escape' };

const onApple = () => APPLE.test(navigator.platform);

/** "Ctrl Shift M" as the caps printed on this keyboard. Ctrl shortcuts also answer to Command. */
export function keyCaps(shortcut: string): string[] {
  const keys = shortcut.split(' ').filter(Boolean);
  return onApple() ? keys.map((key) => APPLE_KEYS[key] ?? key) : keys;
}

/** The same keys in the form `aria-keyshortcuts` expects. */
export function ariaKeys(shortcut: string | undefined): string | undefined {
  if (!shortcut) return undefined;
  return shortcut
    .split(' ')
    .filter(Boolean)
    .map((key) => (key === 'Ctrl' && onApple() ? 'Meta' : ARIA_KEYS[key] ?? key))
    .join('+');
}
