import { parseAppLink } from '@/lib/rooms/app-link';
import { parseInviteLink } from '@/lib/rooms/invite-link';
import { cutTitle, gifLabel, gifLink, type GifLink } from '../gifs/gif-link';

/** A full friend code after an @, standing alone. The server decides the same
 * way whom a message mentions. */
const mention = /(?<![\p{L}\p{N}@\-_/#])@(?<code>clr-[a-z2-7]{4}-[a-z2-7]{4})(?![\p{L}\p{N}@\-_/#])/u;
/** Lines between two rows of three backticks. A word after the first ones names
 * the language, and nobody needs to read it. */
const block = /(?<=^|\n)```[\w+#.-]*[^\S\n]*\n(?<block>[^]*?)\n?```[^\S\n]*(?:\n|$)/u;
/** Text between backticks on one line, with as many before it as after it. */
const inline = /(?<!`)(?<ticks>`{1,3})(?!`)(?<inline>[^\n]+?)(?<!`)\k<ticks>(?!`)/u;
/** Neither spaces nor characters that nobody sees belong to an address. */
const address = /https?:\/\/[^\s\p{C}<>"]+/u;

const special = new RegExp([block, inline, mention, address].map(({ source }) => source).join('|'), 'giu');
const mentions = new RegExp(mention.source, 'giu');
const addresses = new RegExp(address.source, 'gu');

/** A part of a message and how to show it. All of it stays text. */
export type TextPart =
  | { kind: 'text'; text: string }
  | { kind: 'person'; code: string }
  /** A web page or a room of this server. */
  | { kind: 'link'; to: 'page' | 'room'; text: string; href: string }
  /** The link into a group of this server. */
  | { kind: 'invitation'; code: string; href: string }
  /** A picture, on lines of its own. */
  | { kind: 'gif'; gif: GifLink; href: string }
  | { kind: 'code'; text: string; block: boolean };

/** The text of a message in order, with the people it mentions, its links and
 * its code in their place. Codes of anyone else stay plain text. */
export function textParts(body: string, known: (code: string) => boolean): TextPart[] {
  const parts: TextPart[] = [];
  let end = 0;
  for (const match of body.matchAll(special)) {
    const found = partOf(match, known);
    if (!found) continue;
    if (match.index > end) parts.push({ kind: 'text', text: body.slice(end, match.index) });
    parts.push(found.part);
    end = match.index + found.length;
  }
  if (end < body.length) parts.push({ kind: 'text', text: body.slice(end) });
  return parts;
}

function partOf(match: RegExpMatchArray, known: (code: string) => boolean): { part: TextPart; length: number } | undefined {
  const [{ length }, groups] = [match[0], match.groups!];
  if (groups.block !== undefined) return { part: { kind: 'code', text: groups.block, block: true }, length };
  if (groups.inline !== undefined) return { part: { kind: 'code', text: groups.inline, block: false }, length };
  if (groups.code !== undefined) {
    const code = friendCode(groups.code);
    return known(code) ? { part: { kind: 'person', code }, length } : undefined;
  }
  const text = withoutPunctuation(match[0]);
  const gif = gifLink(text);
  const part = gif ? { kind: 'gif' as const, gif, href: text } : link(text);
  return part && { part, length: text.length };
}

/** Every mention in a text: whom, and where its @ is. */
export function friendCodes(text: string) {
  return Array.from(text.matchAll(mentions), match => ({ index: match.index, code: friendCode(match[1]!) }));
}

const friendCode = (typed: string) => 'clr-' + typed.slice(4).toUpperCase();

/** What usually ends a sentence, and not the address at its end. */
const punctuation = /[.,;:!?'"»”’…。，、！？；：）」』】》]/u;
const brackets: Record<string, string> = { ')': '(', ']': '[', '}': '{' };

function withoutPunctuation(address: string) {
  let text = address;
  for (;;) {
    const last = text.at(-1)!;
    const opening = brackets[last];
    // An address may have a pair of its own.
    if (opening ? text.split(last).length <= text.split(opening).length : !punctuation.test(last)) return text;
    text = text.slice(0, -1);
  }
}

function link(text: string): Extract<TextPart, { kind: 'link' | 'invitation' }> | undefined {
  let url: URL;
  try { url = new URL(text); } catch { return; }
  // A name before the host only serves to make it look like another one.
  if (url.username || url.password) return;
  const app = parseAppLink(text);
  if (app?.kind === 'group' && app.origin === window.location.origin) return { kind: 'invitation', code: app.code, href: url.href };
  const room = parseInviteLink(url.href)?.sameOrigin && url.hash;
  return { kind: 'link', to: room ? 'room' : 'page', text, href: url.href };
}

/** The text as it reads on screen, with names in place of friend codes. */
export function readable(body: string, known: (code: string) => boolean, nameOf: (code: string) => string) {
  return body.replace(mentions, (typed: string, code: string) => known(friendCode(code)) ? '@' + nameOf(friendCode(code)) : typed);
}

/** The text on a line that has no room for pictures. The link of a GIF may have
 * been cut off there, and still says what it is. */
export function withoutPictures(text: string) {
  return text.replace(addresses, typed => {
    const word = withoutPunctuation(typed);
    const gif = gifLink(word);
    if (gif) return gifLabel(gif.title) + typed.slice(word.length);
    const title = typed.endsWith('…') ? cutTitle(typed.slice(0, -1)) : undefined;
    return title === undefined ? typed : gifLabel(title) + '…';
  });
}

/** What there is to copy: the links of the GIFs, and the text unless they are
 * all of it. */
export function copyable(body: string) {
  const parts = textParts(body, () => false);
  const links = parts.flatMap(part => part.kind === 'gif' ? [part.href] : []);
  return { links, text: parts.some(part => 'text' in part && part.text.trim()) };
}

const emoji = /^(?:\p{RI}{2}|[\d#*]\ufe0f?\u20e3|(?:\p{Emoji_Presentation}|\p{Extended_Pictographic}\ufe0f?)\p{EMod}?(?:\u200d(?:\p{Emoji_Presentation}|\p{Extended_Pictographic}\ufe0f?)\p{EMod}?)*[\u{e0020}-\u{e007f}]*|\s)+$/u;

/** A few emoji and nothing else. They say more when they are large. */
export function onlyEmoji(body: string) {
  // Some signs are among them that people read as text, such as a trademark.
  return body.length <= 60 && /\p{Emoji_Presentation}|\ufe0f/u.test(body) && emoji.test(body);
}

/** Text in turns: not found, found, not found and so on. */
export function found(text: string, term: string) {
  return text.split(new RegExp('(' + term.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&') + ')', 'i'));
}
