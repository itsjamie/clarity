/** What is heard right now: one voice message or video at a time. A voice
 * message in the making has that place too, so nothing plays into it. */
export class Playing {
  #stop?: () => void;

  stop() { this.#stop?.(); }

  /** Stops the one before, and remembers how to stop this one. The returned
   * function says that there is nothing left to stop. */
  begin(stop: () => void) {
    const before = this.#stop;
    this.#stop = stop;
    if (before !== stop) before?.();
    return () => { if (this.#stop === stop) this.#stop = undefined; };
  }
}
