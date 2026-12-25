import { friendCodes } from './message-text';

/** The names that stand for one person here, with their codes, the longest
 * first. A name that two people share is not among them, and neither is one
 * that reads like a friend code. A text field says the code of those people
 * instead, so nobody is ever mistaken for somebody else. */
export type Names = readonly { name: string; code: string }[];

export function namesOf(people: readonly { name: string; code: string }[]): Names {
  const alike = (name: string) => people.filter(other => other.name.toLowerCase() === name.toLowerCase()).length;
  return people.filter(({ name }) => alike(name) === 1 && friendCodes('@' + name).length === 0).sort((a, b) => b.name.length - a.name.length);
}

/** What may not stand right before or after a mention. */
const part = '[\\p{L}\\p{N}@\\-_/#]';
const start = new RegExp('(?<!' + part + ')@', 'gu');
const goesOn = new RegExp('^' + part, 'u');

/** What a text field means: the same with friend codes in place of the names.
 * Upper and lower case are alike. */
export function coded(text: string, names: Names) {
  let meant = '';
  let end = 0;
  for (const { index } of text.matchAll(start)) {
    const from = index + 1;
    const person = names.find(({ name }) => {
      const after = from + name.length;
      return text.slice(from, after).toLowerCase() === name.toLowerCase() && !goesOn.test(text.slice(after, after + 2));
    });
    if (!person) continue;
    meant += text.slice(end, from) + person.code;
    end = from + person.name.length;
  }
  return meant + text.slice(end);
}

/** A message the way it goes into a text field. Its codes stay where a name
 * would be read as another one, such as "Mara" before the word "Lind" when
 * there is a Mara Lind too. */
export function shown(text: string, names: Names) {
  let typed = '';
  let end = 0;
  for (const { index, code } of friendCodes(text)) {
    typed += text.slice(end, index + 1) + word(code, names);
    end = index + 1 + code.length;
  }
  typed += text.slice(end);
  return coded(typed, names) === text ? typed : text;
}

/** How a text field names somebody. */
export const word = (code: string, names: Names) => names.find(person => person.code === code)?.name ?? code;

/** Who fits what someone types after an @: first the names that start with it,
 * then the ones with such a word, then the rest. */
export function fitting(codes: readonly string[], nameOf: (code: string) => string, typed: string) {
  const search = typed.toLowerCase();
  return codes.map(code => {
    const name = nameOf(code).toLowerCase();
    const rank = name.startsWith(search) ? 0 : name.split(/\s+/u).some(part => part.startsWith(search)) ? 1
      : name.includes(search) || code.toLowerCase().includes(search) ? 2 : undefined;
    return { code, name, rank };
  }).filter(person => person.rank !== undefined)
    .sort((a, b) => a.rank! - b.rank! || a.name.localeCompare(b.name)).map(({ code }) => code);
}
