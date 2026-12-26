import type { MediaPreference } from '@/generated/protocol';
import { loadAppSettings, saveAppSettings, type VoiceChoices } from '@/lib/settings/app-settings';
import type { NotSharing } from './share-publisher-machine';
import type { RestingMic } from './voice-machine';
import type { Settings } from './voice-playback';

/** What someone chose for their calls, there with or without one. This browser
 * keeps the devices, push to talk and the processing. What they did to the sound
 * of one person, and being deafened, goes with the tab or the groups account.
 * Never holds live tracks or permission requests. */
export class VoicePreferences {
  routing: MediaPreference = 'automatic';
  #choices = loadAppSettings().voice;
  #resting: RestingMic['kind'] = 'muted';
  readonly #watchers = new Set<() => void>();
  readonly listeners = new Map<string, Settings>();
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

  /** For another groups account, which knows other people. */
  forget() {
    this.routing = 'automatic';
    this.#resting = 'muted';
    this.sharing = { kind: 'idle' };
    this.listeners.clear();
  }
}
