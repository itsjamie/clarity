import type { ChannelMessage } from '@/generated/protocol';

/** A message with its place among the ones around it. */
export interface MessageRow {
  message: ChannelMessage;
  /** Undefined for a time that no calendar has. */
  sent?: Date;
  /** The first message of its day. */
  newDay: boolean;
  /** Stands below the line that says "New". */
  firstNew: boolean;
  /** Goes on from the message before it, so it needs no name of its own. */
  grouped: boolean;
}

/** Messages by one person within this many seconds belong together. */
const TOGETHER = 300;

export function messageRows(messages: readonly ChannelMessage[], line?: string): MessageRow[] {
  let day: string | undefined;
  return messages.map((message, index) => {
    const before = messages[index - 1];
    const sent = dateOf(message);
    const newDay = !!sent && sent.toDateString() !== day;
    if (sent) day = sent.toDateString();
    const firstNew = message.id === line;
    const wait = before ? message.sentAt - before.sentAt : TOGETHER;
    const grouped = !newDay && !firstNew && !message.reply && before?.author === message.author && wait >= 0 && wait < TOGETHER;
    return { message, ...(sent && { sent }), newDay, firstNew, grouped };
  });
}

export function dateOf({ sentAt }: Pick<ChannelMessage, 'sentAt'>) {
  const date = new Date(sentAt * 1000);
  return Number.isFinite(date.getTime()) ? date : undefined;
}

/** "Today", "Yesterday", or the weekday and date. The year only when it is
 * another one. */
export function dayLabel(day: Date, now = new Date()) {
  if (day.toDateString() === now.toDateString()) return 'Today';
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (day.toDateString() === yesterday.toDateString()) return 'Yesterday';
  return day.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric',
    ...(day.getFullYear() !== now.getFullYear() && { year: 'numeric' }) });
}

// Making one of these takes longer than using it, and a history needs hundreds.
const short = new Intl.DateTimeFormat(undefined, { timeStyle: 'short' });
const full = new Intl.DateTimeFormat(undefined, { dateStyle: 'full', timeStyle: 'medium' });
export const clock = (date: Date) => short.format(date);
export const fullTime = (date: Date) => full.format(date);
