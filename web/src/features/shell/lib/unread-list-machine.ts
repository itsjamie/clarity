/** Each visit to Home starts in summary (the first eight conversations).
 * Show more and Show fewer toggle between summary and expanded (all).
 * Neither is terminal. The current roster always determines the rows. */
export type UnreadList = { kind: 'summary' } | { kind: 'expanded' };

export function toggleUnreadList(list: UnreadList): UnreadList {
  return list.kind === 'summary' ? { kind: 'expanded' } : { kind: 'summary' };
}
