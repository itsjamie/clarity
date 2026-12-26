/** How far each file is that someone moves, in whole percent. It changes many
 * times a second and one line on screen shows it, so it has its own listeners. */
export class Progress {
  readonly #percents = new Map<string, number>();
  readonly #listeners = new Set<() => void>();

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  };

  /** Under the nonce of what goes up, or the message of what comes down.
   * Nothing before its first byte, and after its last one. */
  get = (id: string) => this.#percents.get(id);

  /** `share` goes from 0 to 1. Without one it is over. */
  tell(id: string, share?: number) {
    const percent = share === undefined ? undefined : Math.max(0, Math.floor(share * 100));
    if (percent === this.#percents.get(id)) return;
    if (percent === undefined) this.#percents.delete(id);
    else this.#percents.set(id, percent);
    this.#listeners.forEach(listener => listener());
  }
}
