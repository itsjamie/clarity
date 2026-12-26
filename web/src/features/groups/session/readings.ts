import type { GroupReply } from '@/generated/protocol';
import { partLimit, type Read, type Shown } from './channel-machine';

/** What someone sees of a conversation: the first and the last message there. */
export interface Sight { first: string; last: string }

/** How old a message on screen may get. A few changes have no number, such as a
 * block by someone else. */
const COUNTED = 60_000;
/** The same where the server counts nothing. */
const UNCOUNTED = 5_000;
/** Three parts are read at once, and after that one every five seconds. */
const PACE = 5_000;
const AHEAD = 2 * PACE;

/** Stands for the end of a conversation, which may have no message. */
const END = '';

/** Which messages of the run on screen have to be read again. They are read one
 * part at a time, and something that comes back on screen at once.
 *
 * The server counts what happens in a conversation. Every part of it comes with
 * the number at that time, and so does every roster. When a roster has another
 * number than a part, the part is old. It does not matter whose change it was,
 * so nothing is counted here. A part is also old after a minute. Older servers
 * have no numbers, and there it is old after five seconds. An archive has none
 * either, but nothing changes there.
 *
 * Everybody behind an address shares what the server answers in a minute. One
 * person who reacts without a pause must not use that up, so reading again has a
 * pace of its own. */
export class Readings {
  /** The number that each message was read at, and when it is old in any case. */
  readonly #read = new Map<string, { activity?: number; until: number }>();
  /** Up to when the pace has room for what was read again. */
  #spent = -Infinity;

  /** What a new roster says about the conversation. */
  count(activity?: number) {
    for (const [id, reading] of this.#read) if (reading.activity !== activity) this.#read.delete(id);
  }

  /** The part of a page that has to be read again now. Without a sight that is
   * about its end. */
  due({ page: { messages }, query }: Shown, sight: Sight | undefined, now: number): Read | undefined {
    const place = (id?: string) => messages.findIndex(message => message.id === id);
    const until = (index: number) => this.#read.get(messages[index]?.id ?? END)?.until ?? -Infinity;
    const end = place(sight?.last) + 1 || messages.length;
    const first = place(sight?.first);
    let oldest = first < 0 || first >= end ? Math.max(0, end - partLimit) : first;
    // Behind the last message is the end.
    const last = end === messages.length ? end : end - 1;
    for (let index = oldest; index <= last; index++) if (until(index) < until(oldest)) oldest = index;
    if (now < Math.max(until(oldest), this.#spent - AHEAD)) return;
    return messages.length - oldest <= partLimit ? query : { ...query, before: messages[Math.min(end, oldest + partLimit)]!.id };
  }

  /** What was due is on its way. */
  asked(now: number) { this.#spent = Math.max(this.#spent, now) + PACE; }

  /** A part of the page was just read. */
  read({ messages, activity }: Messages, before: string | undefined, now: number, archived = false) {
    const reading = { activity, until: now + (activity === undefined && !archived ? UNCOUNTED : COUNTED) };
    for (const { id } of messages) this.#read.set(id, reading);
    if (before === undefined) this.#read.set(END, reading);
  }

  /** The server had no time. Asking for another part at once would not help. */
  refused(now: number) { this.#spent = now + AHEAD + PACE; }

  /** Something else is on screen, or anything there may have changed. */
  forget() { this.#read.clear(); }
}

type Messages = Extract<GroupReply, { type: 'messages' }>;
