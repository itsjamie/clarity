import { inAppWindow, shortcutKeys } from './shortcut-keys';

afterEach(() => vi.unstubAllGlobals());

it('names the keys of each shortcut', () => {
  expect(shortcutKeys('palette', false)).toBe('Ctrl K');
  expect(shortcutKeys('add-friend', false)).toBe('Ctrl Shift A');
  expect(shortcutKeys('settings', false)).toBe('Ctrl ,');
});

it('offers the new room shortcut only where the browser delivers it', () => {
  expect(shortcutKeys('create-room', false)).toBeUndefined();
  expect(shortcutKeys('create-room', true)).toBe('Ctrl N');
});

it('knows an installed app window from a browser tab', () => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === '(display-mode: standalone)' }));
  expect(inAppWindow()).toBe(true);
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  expect(inAppWindow()).toBe(false);
});
