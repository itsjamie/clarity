// The name an account shows to people in its groups. Mirrors
// `clarity_protocol::profile`, with the same test cases.

import { isValidFriendCode } from './friend-code';

/** Longest shared name, in characters rather than UTF-16 units. */
export const MAX_PROFILE_NAME_CHARS = 40;

/** Breaks the line, changes the reading order or draws nothing. A name with
 * one of these can look like someone else's name, or like no name at all. */
const HIDDEN = new RegExp('[' + [
  '\\p{Cc}\\p{Cs}',
  // Combining marks and variation selectors, except U+FE0F.
  '\\u034f\\u17b4\\u17b5\\u180b-\\u180f\\ufe00-\\ufe0e',
  '\\u00ad\\u061c\\u115f\\u1160',
  // Zero-width characters and direction marks.
  '\\u200b-\\u200f',
  // Line separators, then direction embeddings and overrides.
  '\\u2028-\\u202e',
  // Joiners, then direction isolates.
  '\\u2060-\\u206f',
  '\\u2800\\u3164\\ufeff\\uffa0\\ufff0-\\ufffb',
  '\\u{1bca0}-\\u{1bca3}\\u{1d173}-\\u{1d17a}\\u{e0000}-\\u{e0fff}',
].join('') + ']', 'gu');

/** The part of a local display name that can be shared. Empty if none can. */
export function shareableName(input: string): string {
  const spaced = input.replace(/\p{White_Space}+/gu, ' ').replace(HIDDEN, '');
  const joined = spaced.replace(/ +/gu, ' ').trim();
  const name = Array.from(joined).slice(0, MAX_PROFILE_NAME_CHARS).join('').trimEnd();
  // U+FE0F picks the color form of a symbol. It draws nothing on its own.
  return /^\ufe0f+$/u.test(name) || isCode(name) ? '' : name;
}

/** People compare friend codes to know who someone is, so nobody can use one
 * as a name. A plain eight-letter name such as "Jonathan" is fine. */
function isCode(name: string): boolean {
  return /^clr/iu.test(name.replace(/[^a-z0-9]/giu, '')) && isValidFriendCode(name);
}
