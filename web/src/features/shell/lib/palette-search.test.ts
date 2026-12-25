import { fold, found } from './palette-search';

const item = (label: string, context?: string, code?: string) => ({ label, context, code });
const labels = (query: string, ...items: ReturnType<typeof item>[]) => found(query, items).map(({ label }) => label);

it('leaves out accents and capitals', () => {
  expect(['Kovács', 'SØREN Łukasz', 'Straße', 'Ægir'].map(fold)).toEqual(['kovacs', 'soren lukasz', 'strasse', 'aegir']);
  expect(labels('kovacs', item('Mara Kovács'))).toEqual(['Mara Kovács']);
  expect(labels('Soren', item('Søren Østergård'))).toEqual(['Søren Østergård']);
});

it('puts the surest match first: whole, start, start of a word, inside, words with the context', () => {
  expect(labels('general', item('news', 'General talk'), item('degenerals'), item('old-general'), item('general talk'), item('general')))
    .toEqual(['general', 'general talk', 'old-general', 'degenerals', 'news']);
});

it('keeps the order of what fits equally well', () => {
  expect(labels('general', item('general', 'Weekend crew'), item('general', 'Book club'))).toHaveLength(2);
  const items = [item('general', 'Weekend crew'), item('general', 'Book club')];
  expect(found('general', items)).toEqual(items);
  expect(found('general', [...items].reverse())).toEqual([...items].reverse());
});

it('finds a place by the start of its words and of its group', () => {
  const items = [item('general', 'Weekend crew'), item('general', 'Book club'), item('films', 'Weekend crew')];
  expect(found('crew gen', items)).toEqual([items[0]]);
  expect(found('weekend', items)).toEqual([items[0], items[2]]);
  expect(found('crew book', items)).toEqual([]);
});

it('guesses by the order of the letters only when nothing has the words', () => {
  expect(labels('gnrl', item('general'), item('films'))).toEqual(['general']);
  expect(labels('studio', item('Set up audio'), item('Studio North'))).toEqual(['Studio North']);
  expect(labels('zz', item('general'))).toEqual([]);
});

it('takes a name the way people write it', () => {
  expect(labels('#general', item('general'))).toEqual(['general']);
  expect(labels('@mara ', item('Mara'))).toEqual(['Mara']);
  expect(labels('#', item('general'))).toEqual([]);
  expect(labels('--', item('general', 'Weekend crew'))).toEqual([]);
});

it('finds a thing by other words that people have for it', () => {
  const items = [{ label: 'Create a room', also: 'share your screen' }, { label: 'Screen sharing' }];
  expect(found('share', items)).toEqual([items[0]]);
  expect(found('screen', items)).toEqual([items[1], items[0]]);
});

it('finds a person by their whole friend code', () => {
  const people = [item('Mara', 'Friend', 'clr-CCCC-DDDD'), item('Dan', 'Friend', 'clr-EEEE-FFFF')];
  expect(found('CLR-cccc-dddd', people)).toEqual([people[0]]);
  expect(found('clr-cccc', people)).toEqual([]);
});
