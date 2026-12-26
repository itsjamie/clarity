import type { VoiceGrant } from '@/features/voice/voice-machine';
import type { VoiceEngine, VoiceSnapshot } from '@/features/voice/voice-engine';
import { VoicePreferences } from '@/features/voice/voice-preferences';
import { forceRelayEnabled } from '@/lib/settings/app-settings';
import type { IceConfiguration } from '@/generated/protocol';
import { mediaTransition, type MediaState } from './media-machine';

/** What becomes of a call's sound. Outdated: the server no longer has the code
 * that this page would load for it, so only a new page helps. */
export type MediaReport = 'connected' | 'failure' | 'outdated' | 'forwardingRequired';

/** A fresh engine for each grant. Dispose before starting the next one. */
export class GroupMedia {
  #state: MediaState<VoiceEngine, VoiceSnapshot> = { kind: 'idle' };
  /** What the user chose for calls. It is here without a call too. */
  readonly preferences = new VoicePreferences();
  readonly #listeners = new Set<() => void>();

  #apply(event: Parameters<typeof mediaTransition<VoiceEngine, VoiceSnapshot>>[1]) {
    const next = mediaTransition(this.#state, event);
    if (next === this.#state) return false;
    this.#state = next;
    return true;
  }

  #notify() { this.#listeners.forEach(listener => listener()); }

  getSnapshot() { return this.#state.kind === 'active' ? this.#state.current : null; }
  subscribe(listener: () => void) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  start(url: string, token: string, update: (report: MediaReport) => void, ice: IceConfiguration | undefined, back: boolean, grant: VoiceGrant) {
    const ticket = Symbol();
    this.#apply({ kind: 'start', ticket });
    void this.#load(ticket, update, async engine => {
      const server = back ? this.preferences.routing === 'server' : forceRelayEnabled();
      if (grant.kind !== 'peers' && !server) return update('forwardingRequired');
      await engine.join(url, token, ice, back, grant);
    }).catch(() => {
      if (this.#state.kind !== 'idle' && this.#state.ticket === ticket) update('failure');
    });
  }

  async #load(ticket: symbol, update: (report: MediaReport) => void, join: (engine: VoiceEngine) => Promise<void>) {
    // Keep the voice SDK out of the guest and screen-sharing startup paths.
    const code = await import('@/features/voice/voice-engine').catch(() => undefined);
    if (this.#state.kind !== 'loading' || this.#state.ticket !== ticket) return;
    if (!code) return update('outdated');
    const { VoiceEngine } = code;
    const engine = new VoiceEngine(snapshot => {
      if (!this.#apply({ kind: 'update', engine, snapshot })) return;
      if (snapshot.kind === 'failed' || snapshot.kind === 'idle') update('failure');
      else if (snapshot.kind === 'connected') update('connected');
      this.#notify();
    }, this.preferences);
    this.#apply({ kind: 'mount', ticket, engine, snapshot: engine.snapshot });
    this.#notify();
    await join(engine);
  }

  refreshIce(ice: IceConfiguration) {
    return this.getSnapshot()?.engine.refreshIce(ice) ?? false;
  }

  /** Retire the previous engine before changing whose voice levels apply. */
  forget(account?: string) {
    this.stop();
    this.preferences.forget(account);
  }

  stop() {
    const previous = this.getSnapshot();
    this.#apply({ kind: 'stop' });
    if (previous) void previous.engine.leave().catch(() => undefined);
    this.#notify();
  }
}
