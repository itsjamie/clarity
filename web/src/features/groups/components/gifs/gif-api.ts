import validate from '@/generated/gif-page-validator.js';
import type { GifPage, GifSearch } from '@/generated/protocol';
import type { Source } from './gif-machine';
import type { Trouble } from './gif-search-machine';

/** Where an image finds a GIF, or its small picture that does not move. */
export const gifAddress = (name: string, { of, pass }: Source) =>
  '/api/v1/gifs/' + (of === 'gif' ? 'file/' : 'still/') + name + '?pass=' + encodeURIComponent(pass);

/** Asks whether there is a GIF now that did not load. Nothing of it comes along.
 * One that is `gone` stays so, and `away` means that nobody answered. */
export async function askForGif(name: string, pass: string, signal: AbortSignal): Promise<'here' | 'gone' | 'refused' | 'away'> {
  try {
    const { ok, status } = await fetch(gifAddress(name, { of: 'gif', pass }), { method: 'HEAD', credentials: 'same-origin', cache: 'no-store', signal });
    return ok ? 'here' : status === 404 ? 'gone' : 'refused';
  } catch { return 'away'; }
}

/** Asks the server for a page of GIFs. The words go into the body, because an
 * address ends up in logs. */
export async function searchGifs(search: GifSearch, signal: AbortSignal): Promise<GifPage | Trouble> {
  try {
    const response = await fetch('/api/v1/gifs/search', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      credentials: 'same-origin',
      cache: 'no-store',
      signal,
      body: JSON.stringify(search),
    });
    if (response.status === 429) return 'busy';
    const page: unknown = await response.json();
    return response.ok && validate(page) ? page as GifPage : 'failed';
  } catch { return 'failed'; }
}
