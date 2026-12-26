import type { GroupCommand, GroupResponse } from '@/generated/protocol';
import { shareableName } from '@/lib/identity/profile-name';
import { identityStore } from '@/lib/presence/presence-service';
import type { GroupsState } from './groups-machine';
import { profileAfter, profileTransition, startProfile, type ProfileDevice, type ProfileSync } from './profile-machine';

/**
 * Runs `profile-machine.ts` beside one account's group socket. The client
 * reports each step of the socket, and sends what `due` returns once nothing
 * else needs it. `wake` asks the client to look again. Another identity or
 * account needs another publisher.
 */
export class ProfilePublisher {
  #sync: ProfileSync;
  #code?: string;
  #timer?: number;
  #unfollow?: () => void;

  constructor(private readonly own: boolean, private readonly wake: () => void) {
    this.#sync = startProfile(own, this.#device().name);
  }

  /** Follows the display name while the client is connected. */
  follow(deviceCode: string) {
    this.rest();
    this.#code = this.own ? deviceCode : undefined;
    this.#unfollow = identityStore.subscribe(this.wake);
  }

  rest() {
    window.clearTimeout(this.#timer);
    this.#unfollow?.();
    this.#unfollow = undefined;
  }

  step(prior: GroupsState, next: GroupsState, response?: GroupResponse) {
    this.#sync = profileAfter(this.#sync, prior, next, response, this.#device());
  }

  /** The command to send now, if any. */
  due(): Extract<GroupCommand, { type: 'setProfile' }> | undefined {
    window.clearTimeout(this.#timer);
    const device = this.#device();
    this.#sync = profileTransition(this.#sync, { kind: 'checked' }, device);
    if (this.#sync.kind !== 'due') return undefined;
    const { name, at } = this.#sync;
    if (at <= device.now) return { type: 'setProfile', name };
    this.#timer = window.setTimeout(this.wake, at - device.now);
    return undefined;
  }

  #device(): ProfileDevice {
    const name = shareableName(identityStore.getSnapshot().displayName ?? '');
    return { own: this.own, code: this.#code, name, now: performance.now() };
  }
}
