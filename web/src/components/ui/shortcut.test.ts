import { ariaKeys, keyCaps } from './shortcut';

const on = (platform: string) => vi.spyOn(navigator, 'platform', 'get').mockReturnValue(platform);

afterEach(() => vi.restoreAllMocks());

describe('keyCaps', () => {
  it('names the keys as they are printed', () => {
    on('Win32');
    expect(keyCaps('Ctrl Shift M')).toEqual(['Ctrl', 'Shift', 'M']);
    on('MacIntel');
    expect(keyCaps('Ctrl Shift M')).toEqual(['⌘', '⇧', 'M']);
  });
});

describe('ariaKeys', () => {
  it('writes them the way screen readers expect', () => {
    on('Win32');
    expect(ariaKeys('Ctrl Shift M')).toBe('Control+Shift+M');
    expect(ariaKeys('Esc')).toBe('Escape');
    on('MacIntel');
    expect(ariaKeys('Ctrl F')).toBe('Meta+F');
  });

  it('has nothing to say without a shortcut', () => {
    expect(ariaKeys(undefined)).toBeUndefined();
    expect(ariaKeys('')).toBeUndefined();
  });
});
