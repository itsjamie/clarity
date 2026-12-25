import { initials } from './initials';

it.each([
  ['Mara Kovács', 'MK'],
  ['Mara (you)', 'M'],
  ['🏕️ Weekend crew 🥾', 'WC'],
  [' 👩‍🚀👨‍🚀 🏕️', '👩‍🚀'],
  ['(…)', '('],
  [' ', '?'],
  ['clr-JOYG-7DSO', 'JO'],
])('shows the letters of a name, or else a whole sign: %j', (name, shown) => {
  expect(initials(name)).toBe(shown);
});
