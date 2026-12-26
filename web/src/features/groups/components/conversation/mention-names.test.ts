import { coded, fitting, namesOf, shown, word } from './mention-names';

const mara = 'clr-MARA-MARA';
const lind = 'clr-LIND-LIND';
const dan = 'clr-DANI-DANI';
const twin = 'clr-TWIN-TWIN';
const names = namesOf([
  { name: 'Mara', code: mara }, { name: 'Mara Lind', code: lind }, { name: 'Dan', code: dan }, { name: 'dan', code: twin },
]);

it.each([
  ['hi @Mara, look', 'hi @' + mara + ', look'],
  ['@Mara Lind and @Mara', '@' + lind + ' and @' + mara],
  ['(@Mara)\n@Mara Lind!', '(@' + mara + ')\n@' + lind + '!'],
  ['nobody@Mara @Marabel @Mara_x @Nobody', 'nobody@Mara @Marabel @Mara_x @Nobody'],
  ['@', '@'],
  ['@Mara\u{1f600}', '@' + mara + '\u{1f600}'],
])('shows names and sends codes: %s', (typed, text) => {
  expect(coded(typed, names)).toBe(text);
  expect(shown(text, names)).toBe(typed);
});

it('reads a name in any case', () => {
  expect(coded('@mara lind', names)).toBe('@' + lind);
});

it('never mistakes someone for another person of that name', () => {
  expect(coded('@Dan', names)).toBe('@Dan');
  expect(shown('@' + dan, names)).toBe('@' + dan);
  expect([word(dan, names), word(mara, names)]).toEqual([dan, 'Mara']);
  // "@Mara Lind" would mean the other one.
  expect(shown('@' + mara + ' Lind', names)).toBe('@' + mara + ' Lind');
  expect(shown('@clr-GONE-GONE', names)).toBe('@clr-GONE-GONE');
  // Someone who is called like the code of somebody else.
  expect(namesOf([{ name: mara, code: dan }])).toEqual([]);
});

it('offers names that start with what was typed first', () => {
  const people: Record<string, string> = { [mara]: 'Mara', [lind]: 'Tom Amari', [dan]: 'Amy', [twin]: 'Ben' };
  const fit = (typed: string) => fitting(Object.keys(people), code => people[code]!, typed);
  expect(fit('am')).toEqual([dan, lind]);
  expect(fit('ar')).toEqual([mara, lind]);
  expect(fit('')).toEqual([dan, twin, mara, lind]);
  expect(fit('clr-ma')).toEqual([mara]);
  expect(fit('zoe')).toEqual([]);
});
