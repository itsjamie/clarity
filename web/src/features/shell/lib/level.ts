/** What a phone shows at one time. A page and a list keep the tab bar. Content
 * takes the whole screen and has Back. Wider screens show the list and the
 * content side by side, so there the level changes nothing. */
export type Level = 'page' | 'list' | 'content';

/** The path decides, and for groups the history entry too, so the browser's
 * own Back moves between the levels. Without a group there are no channels to
 * list, and the way to the first one, or why there is none, is the page of
 * that tab. */
export function levelOf(pathname: string, entry: { visit?: number; list?: boolean }, groupless = false): Level {
  if (pathname === '/' || pathname === '/friends') return 'page';
  if (pathname === '/groups') return groupless ? 'page' : entry.visit === undefined || entry.list ? 'list' : 'content';
  return pathname === '/settings' ? 'list' : 'content';
}
