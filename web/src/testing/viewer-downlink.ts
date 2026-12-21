// A single FIFO for both lab transports. At 1 kbps one bit takes 1 ms.
// A timer services only the head it was scheduled for. Opening the link
// drains the backlog before new arrivals, disconnect discards it.
export class ViewerDownlink {
  #kbps = 0;
  #queue: { finish: number; send: () => void }[] = [];
  #timer?: ReturnType<typeof setTimeout>;
  #delivered = 0;
  #dropped = 0;

  counters() {
    return { delivered: this.#delivered, dropped: this.#dropped, time: performance.now() };
  }

  limit(rate: number) {
    this.#kbps = rate;
    if (rate === 0) {
      clearTimeout(this.#timer);
      this.#queue.splice(0).forEach(packet => packet.send());
    }
  }

  discard() {
    clearTimeout(this.#timer);
    this.#queue.length = 0;
  }

  receive(bytes: number, deliver: () => void) {
    const send = () => {
      this.#delivered += bytes;
      deliver();
    };
    if (!this.#kbps) return send();
    const now = performance.now();
    const finish = Math.max(now, this.#queue.at(-1)?.finish ?? now) + bytes * 8 / this.#kbps;
    if (finish - now > 80) {
      this.#dropped++;
      return;
    }
    this.#queue.push({ finish, send });
    if (this.#queue.length === 1) this.#schedule();
  }

  #schedule() {
    const head = this.#queue[0];
    if (!head) return;
    this.#timer = setTimeout(() => {
      if (head !== this.#queue[0]) return;
      const now = performance.now();
      while (this.#queue.length && this.#queue[0].finish <= now) this.#queue.shift()!.send();
      this.#schedule();
    }, Math.ceil(head.finish - performance.now()));
  }
}
