import { readDeviceCode } from './device-code-text';

const here = 'https://clarity.test';
const read = (text: string) => readDeviceCode(text, here);
const code = 'K7QM4RTX9P';
const invitation = '0123456789abcdef0123456789abcdef';

it('takes the code as people type it, and out of its link', () => {
  for (const text of ['K7QM4-RTX9P', 'k7qm4rtx9p', ' K7QM4 RTX9P ', here + '/link#' + code, 'Open this: ' + here + '/link#K7QM4-RTX9P.']) {
    expect(read(text)).toMatchObject({ code });
  }
});

it.each([
  ['a code that lost its last character', 'K7QM4-RTX9', 'That isn’t the whole code. It looks like K7QM4-RTX9P.'],
  // As long as a friend code.
  ['a code that lost its last two characters', 'K7QM4-RTX', 'That isn’t the whole code. It looks like K7QM4-RTX9P.'],
  // Nobody writes these letters into a code, because they look like digits.
  ['a letter that no code has', 'K7QM4-RTX9O', 'That isn’t the whole code. It looks like K7QM4-RTX9P.'],
  ['a link that lost its end', here + '/link#K7QM4', 'That isn’t the whole code. It looks like K7QM4-RTX9P.'],
  ['another server', 'https://friends.example/link#' + code, 'This code is for friends.example. Open its link instead.'],
  ['an invitation', here + '/join#' + invitation, 'This is an invitation to a group. The other device shows its code under Linked devices.'],
  ['the bare code of an invitation', invitation, 'This is an invitation to a group. The other device shows its code under Linked devices.'],
  ['a friend code', 'clr-abcd-efgh', 'This is a friend code. The other device shows its code under Linked devices.'],
])('says what is wrong with %s', (_, text, problem) => {
  expect(read(text)).toEqual({ problem });
});
