import { detectShortcutPlatform, shortcutHint } from './shortcut-hints';

describe('shortcut hints', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('spells out Ctrl off Apple platforms', () => {
    const windows = { apple: false, appWindow: false };
    expect(shortcutHint('palette', windows)).toBe('Ctrl+K');
    expect(shortcutHint('add-friend', windows)).toBe('Ctrl+Shift+A');
    expect(shortcutHint('settings', windows)).toBe('Ctrl+,');
  });

  it('uses ⌘ on Apple platforms', () => {
    const mac = { apple: true, appWindow: false };
    expect(shortcutHint('palette', mac)).toBe('⌘K');
    expect(shortcutHint('add-friend', mac)).toBe('⌘⇧A');
    expect(shortcutHint('settings', mac)).toBe('⌘,');
  });

  it('advertises the new-room shortcut only where the browser delivers it', () => {
    expect(shortcutHint('create-room', { apple: false, appWindow: false })).toBeNull();
    expect(shortcutHint('create-room', { apple: true, appWindow: false })).toBeNull();
    expect(shortcutHint('create-room', { apple: false, appWindow: true })).toBe('Ctrl+N');
    expect(shortcutHint('create-room', { apple: true, appWindow: true })).toBe('⌘N');
  });

  it('detects the platform and display mode', () => {
    vi.stubGlobal('navigator', { platform: 'MacIntel', userAgent: '' });
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: query === '(display-mode: standalone)' }));
    expect(detectShortcutPlatform()).toEqual({ apple: true, appWindow: true });

    vi.stubGlobal('navigator', { userAgentData: { platform: 'Windows' }, platform: '', userAgent: '' });
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    expect(detectShortcutPlatform()).toEqual({ apple: false, appWindow: false });
  });
});
