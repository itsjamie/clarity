/** When something that is still to come ends, for the middle of a sentence:
 * "tomorrow at 14:05", "Thu, Dec 31 at 14:05". */
export function moment(seconds: number, now = new Date()) {
  const date = new Date(seconds * 1000);
  const isDay = (days: number) => date.toDateString() === new Date(now.getFullYear(), now.getMonth(), now.getDate() + days).toDateString();
  const day = isDay(0) ? 'today' : isDay(1) ? 'tomorrow' : date.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
  return day + ' at ' + date.toLocaleTimeString(undefined, { timeStyle: 'short' });
}

/** Ends a sentence whose last words may be such a moment. In some countries it
 * brings a period of its own: "tomorrow at 2:05 p.m." */
export const sentence = (words: string) => words.endsWith('.') ? words : words + '.';
