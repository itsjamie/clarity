import {
  APP_SETTINGS_STORAGE_KEY,
  loadAppSettings,
  saveAppSettings,
} from './app-settings';

class FakeStorage {
  #entries = new Map<string, string>();
  getItem = (key: string): string | null => this.#entries.get(key) ?? null;
  setItem = (key: string, value: string): void => {
    this.#entries.set(key, value);
  };
}

const voice = {
  input: '', output: '', pushToTalk: false,
  processing: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
};
const quickReactions = ['👍', '❤️', '😂'];
const recentEmoji: string[] = [];

describe('app settings', () => {
  it('returns the defaults when nothing is stored', () => {
    expect(loadAppSettings(new FakeStorage())).toEqual({
      forceRelay: false,
      captureMode: 'text',
      captureResolution: '1440p',
      codecMode: 'auto',
      qualityStrategy: 'adaptive',
      captureAudio: true,
      viewerMuted: false,
      viewerVolume: 70,
      quickReactions,
      playGifs: true,
      recentEmoji,
      voice,
    });
  });

  it('starts with defaults when a read is blocked and leaves saved choices untouched', () => {
    const storage = new FakeStorage();
    saveAppSettings({ forceRelay: true, viewerVolume: 30 }, storage);
    const blocked = { getItem: () => { throw new Error('No storage'); }, setItem: storage.setItem };
    expect(loadAppSettings(blocked).voice).toEqual(voice);
    expect(() => saveAppSettings({ playGifs: false }, blocked)).toThrow('No storage');
    expect(loadAppSettings(storage)).toMatchObject({ forceRelay: true, viewerVolume: 30, playGifs: true });
  });

  it('round-trips a partial patch on top of the stored settings', () => {
    const storage = new FakeStorage();
    saveAppSettings({ captureMode: 'motion', forceRelay: true }, storage);
    saveAppSettings({ captureResolution: '4k' }, storage);
    saveAppSettings({ viewerMuted: true, viewerVolume: 35 }, storage);
    expect(loadAppSettings(storage)).toEqual({
      forceRelay: true,
      captureMode: 'motion',
      captureResolution: '4k',
      codecMode: 'auto',
      qualityStrategy: 'adaptive',
      captureAudio: true,
      viewerMuted: true,
      viewerVolume: 35,
      quickReactions,
      playGifs: true,
      recentEmoji,
      voice,
    });
  });

  it('falls back per field when the stored value is invalid', () => {
    const storage = new FakeStorage();
    storage.setItem(
      APP_SETTINGS_STORAGE_KEY,
      JSON.stringify({ captureMode: 'ultra', captureResolution: '8k', captureAudio: 'yes', forceRelay: true, viewerMuted: 'no', viewerVolume: 180, quickReactions: 'love' }),
    );
    expect(loadAppSettings(storage)).toEqual({
      forceRelay: true,
      captureMode: 'text',
      captureResolution: '1440p',
      codecMode: 'auto',
      qualityStrategy: 'adaptive',
      captureAudio: true,
      viewerMuted: false,
      viewerVolume: 70,
      quickReactions,
      playGifs: true,
      recentEmoji,
      voice,
    });
  });

  it('keeps capture preferences between sessions and validates old storage', () => {
    const storage = new FakeStorage();
    saveAppSettings({ codecMode: 'VP8', qualityStrategy: 'fixed' }, storage);
    expect(loadAppSettings(storage)).toMatchObject({ codecMode: 'VP8', qualityStrategy: 'fixed' });
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ codecMode: 'invalid', qualityStrategy: 1 }));
    expect(loadAppSettings(storage)).toMatchObject({ codecMode: 'auto', qualityStrategy: 'adaptive' });
  });

  it('keeps the choices for calls, and checks each one', () => {
    const storage = new FakeStorage();
    const chosen = { input: 'usb', output: 'headset', pushToTalk: true, processing: { ...voice.processing, noiseSuppression: false } };
    saveAppSettings({ voice: chosen }, storage);
    saveAppSettings({ viewerMuted: true }, storage);
    expect(loadAppSettings(storage).voice).toEqual(chosen);
    for (const stored of [null, 'usb', { input: 7, output: 'x'.repeat(300), pushToTalk: 'yes', processing: [] }]) {
      storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ voice: stored }));
      expect(loadAppSettings(storage).voice).toEqual(voice);
    }
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ voice: { input: 'usb', processing: { echoCancellation: false } } }));
    expect(loadAppSettings(storage).voice).toEqual({ ...voice, input: 'usb', processing: { ...voice.processing, echoCancellation: false } });
  });

  it('keeps up to five quick reactions in the order that someone chose, and none when they want none', () => {
    const storage = new FakeStorage();
    saveAppSettings({ quickReactions: ['🎉', '👍'] }, storage);
    expect(loadAppSettings(storage).quickReactions).toEqual(['🎉', '👍']);
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ quickReactions: ['wave', 7, null, '😂', '😂', '<b>', '👍👍', '🐻', '🍕', '🚀', '🎸', '🏁'] }));
    expect(loadAppSettings(storage).quickReactions).toEqual(['😂', '🐻', '🍕', '🚀', '🎸']);
    saveAppSettings({ quickReactions: [] }, storage);
    expect(loadAppSettings(storage).quickReactions).toEqual([]);
  });

  it('plays GIFs by themselves until someone turns that off', () => {
    const storage = new FakeStorage();
    saveAppSettings({ playGifs: false }, storage);
    expect(loadAppSettings(storage).playGifs).toBe(false);
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ playGifs: 'no' }));
    expect(loadAppSettings(storage).playGifs).toBe(true);
  });

  it('turns the words of older versions into the same emoji', () => {
    const storage = new FakeStorage();
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ quickReactions: ['like', 'love', 'laugh', 'celebrate', 'surprised'] }));
    expect(loadAppSettings(storage).quickReactions).toEqual(['👍', '❤️', '😂', '🎉', '😮']);
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ quickReactions: ['surprised'] }));
    // Saving something else writes the emoji too.
    saveAppSettings({ viewerMuted: true }, storage);
    expect(JSON.parse(storage.getItem(APP_SETTINGS_STORAGE_KEY)!)).toMatchObject({ quickReactions: ['😮'] });
    // The words of an object are not among them.
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ quickReactions: ['constructor', 'toString'] }));
    expect(loadAppSettings(storage).quickReactions).toEqual([]);
  });

  it('survives corrupted JSON', () => {
    const storage = new FakeStorage();
    storage.setItem(APP_SETTINGS_STORAGE_KEY, '{not json');
    expect(loadAppSettings(storage)).toEqual({
      forceRelay: false,
      captureMode: 'text',
      captureResolution: '1440p',
      codecMode: 'auto',
      qualityStrategy: 'adaptive',
      captureAudio: true,
      viewerMuted: false,
      viewerVolume: 70,
      quickReactions,
      playGifs: true,
      recentEmoji,
      voice,
    });
  });
});
