import { MAX_PROFILE_NAME_CHARS, shareableName } from './profile-name';

// The same cases as `clarity_protocol::profile`.
describe('shareable name', () => {
  it('trims, joins spaces and limits the length', () => {
    for (const [input, name] of [
      ['Mara', 'Mara'],
      ['  Mara   Lindqvist ', 'Mara Lindqvist'],
      ['Mara\u00a0\u3000L', 'Mara L'],
      ['', ''],
      ['   ', ''],
      ['Zoë 莉莉 Ольга', 'Zoë 莉莉 Ольга'],
      ['I \u2764\ufe0f tea', 'I \u2764\ufe0f tea'],
      // Eight letters could be a code without its prefix.
      ['Jonathan', 'Jonathan'],
      ['clr-fan', 'clr-fan'],
    ]) expect(shareableName(input!)).toBe(name);
    const longest = '\u{1f600}'.repeat(MAX_PROFILE_NAME_CHARS);
    expect(shareableName(longest)).toBe(longest);
    expect(shareableName(longest + 'é')).toBe(longest);
    // The cut can fall on the space between two words.
    expect(shareableName('a'.repeat(39) + ' ' + 'b'.repeat(9))).toBe('a'.repeat(39));
  });

  it('never sends hidden characters', () => {
    for (const [input, name] of [
      ['Ma\0ra', 'Mara'],
      ['Mara\n', 'Mara'],
      ['Mara\tL', 'Mara L'],
      ['Mara\u0085L', 'Mara L'],
      ['Mara\u2028L', 'Mara L'],
      ['Mara\u2029L', 'Mara L'],
      ['\u202earaM', 'araM'],
      ['\u2067Mara\u2069', 'Mara'],
      ['\u200fMara', 'Mara'],
      ['\u061cMara', 'Mara'],
      ['Ma\u200bra', 'Mara'],
      ['Ma\u200dra', 'Mara'],
      ['Ma\u2060ra', 'Mara'],
      ['\ufeffMara', 'Mara'],
      ['Ma\u00adra', 'Mara'],
      ['Mara\u{e0041}', 'Mara'],
      // Half of a pair cannot be sent as JSON the server accepts.
      ['Mara\ud83d', 'Mara'],
      // These render as an empty label.
      ['\u3164', ''],
      ['\u2800\u2800', ''],
      ['\ufe0f', ''],
    ]) expect(shareableName(input!)).toBe(name);
  });

  it('never sends a friend code', () => {
    for (const input of ['clr-ABCD-EFGH', 'CLR ABCD EFGH', '(clr-abcd-efgh)', 'clrabcdefgh']) {
      expect(shareableName(input)).toBe('');
    }
  });
});
