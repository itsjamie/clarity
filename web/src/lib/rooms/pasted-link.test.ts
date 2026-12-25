import { readPastedLink } from './pasted-link';

const code = '0123456789abcdef0123456789abcdef';
const here = 'https://clarity.example';
const read = (text: string) => readPastedLink(text, here);

it('tells what a link of this server opens', () => {
  expect(read(here + '/r/one?access=approval#secret')).toEqual({ kind: 'room', url: here + '/r/one?access=approval#secret' });
  expect(read('Come in: ' + here + '/join#' + code)).toEqual({ kind: 'group', url: here + '/join#' + code, code });
  expect(read(here + '/link#k7qm4-rtx9p')).toEqual({ kind: 'device', url: here + '/link#K7QM4RTX9P', code: 'K7QM4RTX9P' });
});

it('finds the link to a room in a whole message', () => {
  const link = here + '/r/a-1_b?access=public#S3cr-3t_';
  for (const text of [
    ' ' + link + '\r\n', 'Come and watch: ' + link + ' See you #soon!', 'Movie night (' + link + ').', '[' + link + '](' + link + ')',
    link + '?utm_source=chat', 'Our page is https://example.org/r/one and here you get in:\n' + link, link.replace('https://', ''),
  ]) expect(read(text), text).toEqual({ kind: 'room', url: link });
  for (const text of ['Come and watch', 'Come in: ' + link + ' or ' + here + '/r/two#secret', 'See https://example.org/login?next=' + link]) expect(read(text), text).toBeUndefined();
  // The secret is missing, and this one belongs to something else.
  expect(read(here + '/r/one and then #general')).toEqual({ kind: 'broken' });
});

it('names the other server that a link leads to', () => {
  expect(read('https://friends.example/r/one#secret')).toMatchObject({ kind: 'room', host: 'friends.example' });
  expect(read('https://friends.example:8443/join#' + code)).toMatchObject({ kind: 'group', host: 'friends.example:8443', code });
  // Another scheme is another server.
  expect(read('http://clarity.example/join#' + code)).toMatchObject({ host: 'clarity.example' });
});

it('takes the bare code of an invitation as one of this server', () => {
  expect(read(' ' + code.toUpperCase() + ' ')).toEqual({ kind: 'group', url: here + '/join#' + code, code });
});

it('tells an address that opens nothing from words', () => {
  for (const broken of [here + '/r/one', here + '/r/one#', here + '/join#0123', here + '/friends', 'https://example.test/']) expect(read(broken)).toEqual({ kind: 'broken' });
  // Ten letters are too few to be sure of, so a field for them reads them itself.
  for (const words of ['', 'general', 'K7QM4-RTX9P', 'clr-7BAZ-XB6X']) expect(read(words)).toBeUndefined();
});
