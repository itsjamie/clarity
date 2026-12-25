/** A number as a small mark shows it. More than 99 is only "many". */
export const shownCount = (count: number) => (count > 99 ? '99+' : String(count));

/** The same for a screen reader, such as "3 unread" or "1 mention". */
export function countWords(count: number, what: 'unread' | 'mention' | 'request' | 'waiting'): string {
  const several = count !== 1 && (what === 'mention' || what === 'request');
  return `${shownCount(count)} ${what}${several ? 's' : ''}`;
}
