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

  receive(bytes: number, deliver: () => void, dropped?: () => void) {
    const send = () => {
      this.#delivered += bytes;
      deliver();
    };
    if (!this.#kbps) return send();
    const now = performance.now();
    const finish = Math.max(now, this.#queue.at(-1)?.finish ?? now) + bytes * 8 / this.#kbps;
    if (finish - now > 80) {
      this.#dropped++;
      dropped?.();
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

// Count the selected primary video stream on both sides of the FIFO.
// Keep only totals. The RTP marker normally ends a video frame but
// cannot establish that every packet in that frame was delivered.
export class MotionTraffic {
  #ssrc: number;
  #totals = { arrivals: 0, markers: 0, drops: 0, sent: 0, sentMarkers: 0 };

  constructor(ssrc: number) {
    this.#ssrc = ssrc;
  }

  snapshot(ssrc: number) {
    if (ssrc !== this.#ssrc) throw new Error('Motion stream changed during measurement');
    return { ...this.#totals };
  }

  receive(link: ViewerDownlink, packet: Uint8Array, deliver: () => void) {
    // Ignore STUN, DTLS, multiplexed RTCP and unrelated RTP sources.
    const flags = packet[1]!;
    if (packet.length < 12 || packet[0]! >>> 6 !== 2 || (flags >= 192 && flags <= 223) ||
        new DataView(packet.buffer, packet.byteOffset, packet.byteLength).getUint32(8) !== this.#ssrc) {
      return link.receive(packet.length, deliver);
    }
    const marker = flags >>> 7;
    this.#totals.arrivals++;
    this.#totals.markers += marker;
    link.receive(packet.length, () => {
      this.#totals.sent++;
      this.#totals.sentMarkers += marker;
      deliver();
    }, () => { this.#totals.drops++; });
  }
}
