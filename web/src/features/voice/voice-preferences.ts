import type { MediaPreference } from '@/generated/protocol';
import { normalizeFriendCode } from '@/lib/identity/friend-code';
import { loadAppSettings, saveAppSettings, type VoiceChoices } from '@/lib/settings/app-settings';
import { browserStorage } from '@/lib/storage/browser-storage';
import type { NotSharing } from './share-publisher-machine';
import type { RestingMic } from './voice-machine';
import type { Settings } from './voice-playback';

/** What someone chose for their calls, there with or without one. This browser
 * keeps the devices, push to talk, processing and voice volumes. Mute and
 * deafen stay in the tab until the groups account changes.
 * Never holds live tracks or permission requests. */
export class VoicePreferences {
  routing: MediaPreference = 'automatic';
  #choices = loadAppSettings().voice;
  #resting: RestingMic['kind'] = 'muted';
  readonly #watchers = new Set<() => void>();
  readonly listeners = new Map<string, Settings>();
  #account?: string;
  readonly #volumes = new Map<string, number>();
  /** What is still to be said about sharing when a call comes back after a lost connection. */
  sharing: NotSharing = { kind: 'idle' };

  getSnapshot = () => this.#choices;
  subscribe = (watcher: () => void) => {
    this.#watchers.add(watcher);
    return () => this.#watchers.delete(watcher);
  };

  choose(change: Partial<VoiceChoices>) {
    this.#choices = { ...this.#choices, ...change };
    try {
      saveAppSettings({ voice: this.#choices });
    } catch {
      // Without storage the choice counts until the tab closes.
    }
    this.#watchers.forEach(watcher => watcher());
  }

  get input() { return this.#choices.input; }
  set input(input) { this.choose({ input }); }
  get output() { return this.#choices.output; }
  set output(output) { this.choose({ output }); }
  get processing() { return this.#choices.processing; }
  set processing(processing) { this.choose({ processing }); }

  /** How a call starts, which is never with an open microphone. */
  get initial(): RestingMic {
    const { pushToTalk } = this.#choices;
    if (this.#resting === 'reconnected' && !pushToTalk) return { kind: 'reconnected', mode: 'manual' };
    return { kind: this.#resting === 'deafened' ? 'deafened' : 'muted', mode: pushToTalk ? 'ptt' : 'manual' };
  }

  set initial({ kind, mode }) {
    this.#resting = kind;
    const pushToTalk = mode === 'ptt';
    if (pushToTalk !== this.#choices.pushToTalk) this.choose({ pushToTalk });
  }

  // Only a signed friend code is a durable key. A grant's UUID is temporary.
  #volumeKey(code: string) {
    if (this.#account && normalizeFriendCode(code) === code) return 'clarity:voice:volume:' + this.#account + ':' + code;
  }

  /** A mixer can ask on every frame. Read storage once per person. */
  volumeFor = (code: string) => {
    const known = this.#volumes.get(code);
    if (known !== undefined) return known;
    const key = this.#volumeKey(code);
    if (!key) return 100;
    let volume = 100;
    try {
      const saved: unknown = JSON.parse(browserStorage('localStorage').getItem(key) ?? 'null');
      if (typeof saved === 'number' && saved >= 0 && saved <= 100) volume = saved;
    } catch { /* An unreadable choice uses the usual volume. */ }
    this.#volumes.set(code, volume);
    return volume;
  };

  rememberVolume(code: string, volume: number) {
    const key = this.#volumeKey(code);
    if (!key || !Number.isFinite(volume) || volume < 0 || volume > 100) return;
    this.#volumes.set(code, volume);
    try {
      const storage = browserStorage('localStorage');
      if (volume === 100) storage.removeItem(key);
      else storage.setItem(key, String(volume));
    } catch { /* A blocked write still counts in this tab. */ }
  }

  /** Switching groups accounts clears this tab's mix and selects new defaults. */
  forget(account?: string) {
    this.routing = 'automatic';
    this.#resting = 'muted';
    this.sharing = { kind: 'idle' };
    this.listeners.clear();
    this.#account = account;
    this.#volumes.clear();
  }
}
