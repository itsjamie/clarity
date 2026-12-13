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
    });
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
    });
  });

  it('falls back per field when the stored value is invalid', () => {
    const storage = new FakeStorage();
    storage.setItem(
      APP_SETTINGS_STORAGE_KEY,
      JSON.stringify({ captureMode: 'ultra', captureResolution: '8k', captureAudio: 'yes', forceRelay: true, viewerMuted: 'no', viewerVolume: 180 }),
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
    });
  });

  it('keeps capture preferences between sessions and validates old storage', () => {
    const storage = new FakeStorage();
    saveAppSettings({ codecMode: 'VP8', qualityStrategy: 'fixed' }, storage);
    expect(loadAppSettings(storage)).toMatchObject({ codecMode: 'VP8', qualityStrategy: 'fixed' });
    storage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify({ codecMode: 'invalid', qualityStrategy: 1 }));
    expect(loadAppSettings(storage)).toMatchObject({ codecMode: 'auto', qualityStrategy: 'adaptive' });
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
    });
  });
});
