import { copyable, found, onlyEmoji, readable, textParts, withoutPictures } from './message-text';

const mara = 'clr-ABCD-EFGH';
const known = (code: string) => code === mara;
const parts = (body: string) => textParts(body, known);
const plain = (text: string) => ({ kind: 'text', text });
const page = (text: string, href = text) => ({ kind: 'link', to: 'page', text, href });
const code = (text: string, block = false) => ({ kind: 'code', text, block });

describe('mentions in a message', () => {
  it('finds a member wherever the code stands alone', () => {
    expect(parts('Hi @clr-ABCD-EFGH, look')).toEqual([plain('Hi '), { kind: 'person', code: mara }, plain(', look')]);
    expect(parts('@CLR-abcd-efgh')).toEqual([{ kind: 'person', code: mara }]);
  });

  it('leaves everything else as it was typed', () => {
    for (const body of ['me@clr-ABCD-EFGH', '@clr-ABCD-EFGHI', 'x/@clr-ABCD-EFGH', '@clr-ABCD', '@clr-ZZZZ-ZZZZ']) {
      expect(parts(body)).toEqual([plain(body)]);
      expect(readable(body, known, () => 'Mara')).toBe(body);
    }
    expect(parts('')).toEqual([]);
  });

  it('reads as names where there is only text', () => {
    expect(readable('Ask @clr-abcd-EFGH about `code`', known, () => 'Mara')).toBe('Ask @Mara about `code`');
  });
});

describe('links in a message', () => {
  it('leaves the punctuation around an address to the sentence', () => {
    expect(parts('See https://example.com/map. Or (https://example.com/a_(b))!')).toEqual([
      plain('See '), page('https://example.com/map'), plain('. Or ('), page('https://example.com/a_(b)'), plain(')!'),
    ]);
    expect(parts('“https://example.com/?q=1,2&x”')).toEqual([plain('“'), page('https://example.com/?q=1,2&x'), plain('”')]);
  });

  it('opens only web pages', () => {
    for (const body of ['javascript:alert(1)', 'data:text/html,hi', 'file:///C:/x', 'ftp://example.com', 'www.example.com', 'https://', 'http://?']) {
      expect(parts(body)).toEqual([plain(body)]);
    }
  });

  it('does not let an address pretend to be another one', () => {
    expect(parts('https://bank.example@evil.example/')).toEqual([plain('https://bank.example@evil.example/')]);
    // An invisible character turns the reading direction around.
    expect(parts('https://example.com/\u202egnp.exe')).toEqual([page('https://example.com/'), plain('\u202egnp.exe')]);
    expect(parts('https://ex\u0430mple.com')).toEqual([page('https://ex\u0430mple.com', 'https://xn--exmple-4nf.com/')]);
  });

  it('knows the rooms of this server', () => {
    const room = window.location.origin + '/r/abc123?access=x#key';
    expect(parts(room)).toMatchObject([{ to: 'room', href: room }]);
    // Without its key nobody gets in, and another server is another place.
    expect(parts(window.location.origin + '/r/abc123')).toMatchObject([{ to: 'page' }]);
    expect(parts('https://elsewhere.example/r/abc123#key')).toMatchObject([{ to: 'page' }]);
  });

  it('knows an invitation into a group of this server', () => {
    const code = '0b6e746969f748158a8602d8347f951b';
    const href = window.location.origin + '/join#' + code;
    expect(parts('Come in: ' + href + '.')).toEqual([plain('Come in: '), { kind: 'invitation', code, href }, plain('.')]);
    // One that lost its end, another server, and what links a device.
    for (const other of [href.slice(0, -1), 'https://elsewhere.example/join#' + code, window.location.origin + '/link#K7QM4RTX9P'])
      expect(parts(other), other).toMatchObject([{ kind: 'link', to: 'page' }]);
  });
});

describe('GIFs in a message', () => {
  const cat = 'https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat-waves';
  const bare = 'https://media.gifsnap.com/gifs/happy_dance-1.gif';

  it('finds them between words, with their size and title', () => {
    const gif = { name: 'klipy_1.gif', size: { width: 498, height: 281 }, title: 'Happy cat waves' };
    expect(parts('Look: ' + cat + '!')).toEqual([plain('Look: '), { kind: 'gif', gif, href: cat }, plain('!')]);
    expect(parts(bare)).toEqual([{ kind: 'gif', gif: { name: 'happy_dance-1.gif', title: '' }, href: bare }]);
    // Only the one way to write it counts. The rest is a page like any other.
    for (const other of [bare + '?size=1', bare + '#1x0', 'https://media.gifsnap.com/gifs/../a.gif', 'https://media.gifsnap.com/gifs/a.png']) {
      expect(parts(other), other).toMatchObject([{ kind: 'link', to: 'page' }]);
    }
    expect(parts('`' + cat + '`')).toEqual([code(cat)]);
  });

  it('says what they are on a line without pictures, also when their link was cut off there', () => {
    expect(withoutPictures('Look: ' + cat + '. And ' + bare)).toBe('Look: GIF: Happy cat waves. And GIF');
    expect(withoutPictures(cat.slice(0, -2) + '…')).toBe('GIF: Happy cat wav…');
    expect(withoutPictures('Look: ' + cat.slice(0, 45) + '…')).toBe('Look: GIF…');
    expect(withoutPictures('Look: https://media.gifs…')).toBe('Look: GIF…');
    for (const other of ['See https://example.com/a.gif', 'See https://media.example.com/gi…', 'Wait…']) expect(withoutPictures(other)).toBe(other);
  });

  it('has only their links to copy when there is nothing else', () => {
    expect(copyable(cat)).toEqual({ links: [cat], text: false });
    expect(copyable(cat + '\n' + bare)).toEqual({ links: [cat, bare], text: false });
    expect(copyable('Look: ' + cat)).toEqual({ links: [cat], text: true });
    expect(copyable('See https://example.com')).toEqual({ links: [], text: true });
  });
});

describe('code in a message', () => {
  it('keeps what stands between backticks as it is', () => {
    expect(parts('Run `ls -la @clr-ABCD-EFGH` now')).toEqual([plain('Run '), code('ls -la @clr-ABCD-EFGH'), plain(' now')]);
    expect(parts('``a ` b``')).toEqual([code('a ` b')]);
    expect(parts('```one line```')).toEqual([code('one line')]);
    for (const body of ['`', '``', 'a ` b', '`a\nb`']) expect(parts(body)).toEqual([plain(body)]);
  });

  it('takes the lines between two rows of three as one block', () => {
    expect(parts('Look:\n```ts\nif (a) {\n\n  b();\n}\n```\nIt works')).toEqual([plain('Look:\n'), code('if (a) {\n\n  b();\n}', true), plain('It works')]);
    expect(parts('```\n<b>https://example.com</b>\n```')).toEqual([code('<b>https://example.com</b>', true)]);
    // It was never closed.
    expect(parts('```\na')).toEqual([plain('```\na')]);
  });
});

it('sees when a message is only a few emoji', () => {
  for (const body of ['\u{1f389}', '\u{1f44d}\u{1f3fd} \u{1f602}', '\u2764\ufe0f', '\u{1f468}\u200d\u{1f469}\u200d\u{1f467}', '\u{1f1e8}\u{1f1e6}', '1\ufe0f\u20e3']) {
    expect(onlyEmoji(body), body).toBe(true);
  }
  for (const body of ['', ' ', '42', '\u2122', '\u{1f389} yes', '\u{1f389}'.repeat(40)]) expect(onlyEmoji(body), body).toBe(false);
});

it('finds the words of a search as they were typed', () => {
  expect(found('Tent, a tent (2)', 'tent')).toEqual(['', 'Tent', ', a ', 'tent', ' (2)']);
  expect(found('Really (2)?', '(2)?')).toEqual(['Really ', '(2)?', '']);
  expect(found('nothing', 'tent')).toEqual(['nothing']);
});
