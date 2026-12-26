import { APP_SETTINGS_STORAGE_KEY, loadAppSettings } from '@/lib/settings/app-settings';
import { VoicePreferences } from './voice-preferences';

describe('choices for calls', () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it('keeps devices, push to talk and processing for the next visit, and tells who shows them', () => {
    const preferences = new VoicePreferences();
    const told = vi.fn();
    const leave = preferences.subscribe(told);
    preferences.input = 'usb';
    preferences.output = 'headset';
    preferences.processing = { ...preferences.processing, autoGainControl: false };
    preferences.choose({ pushToTalk: true });
    expect(told).toHaveBeenCalledTimes(4);
    leave();
    const later = new VoicePreferences();
    expect(later.getSnapshot()).toEqual(preferences.getSnapshot());
    expect(later).toMatchObject({ input: 'usb', output: 'headset', processing: { autoGainControl: false }, initial: { kind: 'muted', mode: 'ptt' } });
  });

  it('starts a call the way the last one ended, but keeps neither deafening nor people', () => {
    const preferences = new VoicePreferences();
    preferences.initial = { kind: 'deafened', mode: 'ptt' };
    preferences.listeners.set('clr-AAAA-BBBB', { volume: 20, locallyMuted: true });
    preferences.sharing = { kind: 'lost' };
    expect(preferences.initial).toEqual({ kind: 'deafened', mode: 'ptt' });
    expect(new VoicePreferences().initial).toEqual({ kind: 'muted', mode: 'ptt' });
    expect(localStorage.getItem(APP_SETTINGS_STORAGE_KEY)).not.toContain('clr-');
    preferences.forget();
    expect(preferences.initial).toEqual({ kind: 'muted', mode: 'ptt' });
    expect(preferences.listeners.size).toBe(0);
    expect(preferences.sharing).toEqual({ kind: 'idle' });
  });

  it('remembers a microphone that a lost connection closed, unless push to talk was chosen meanwhile', () => {
    const preferences = new VoicePreferences();
    preferences.initial = { kind: 'reconnected', mode: 'manual' };
    expect(preferences.initial).toEqual({ kind: 'reconnected', mode: 'manual' });
    preferences.choose({ pushToTalk: true });
    expect(preferences.initial).toEqual({ kind: 'muted', mode: 'ptt' });
    preferences.forget();
    preferences.choose({ pushToTalk: false });
    expect(preferences.initial).toEqual({ kind: 'muted', mode: 'manual' });
  });

  it('keeps a choice for this visit where nothing can be stored', () => {
    const preferences = new VoicePreferences();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new DOMException('Storage full', 'QuotaExceededError'); });
    preferences.input = 'usb';
    expect(preferences.input).toBe('usb');
    expect(loadAppSettings().voice.input).toBe('');
  });
});
