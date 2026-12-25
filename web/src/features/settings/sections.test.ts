import { sectionOfAnchor, settingsFor, settingsGroups, settingsSection, settingsSections } from './sections';

it('accepts only known sections from the address', () => {
  for (const { id } of settingsSections) expect(settingsSection(id)).toBe(id);
  for (const id of [undefined, '', 'constructor', 'clr-ABCD-EFGH']) expect(settingsSection(id)).toBeUndefined();
});

it('leaves only what rooms use to a browser that can’t keep an identity', () => {
  expect(settingsFor('unsupported').map(({ title, sections }) => [title, ...sections.map(section => section.title)])).toEqual([['Rooms', 'Screen sharing', 'Server and network']]);
  for (const status of ['loading', 'absent', 'ready'] as const) expect(settingsFor(status)).toBe(settingsGroups);
});

it('leads the address of a section that joined another one there', () => {
  expect(settingsSection('video')).toBe('sharing');
  expect(settingsSection('about')).toBe('server');
});

it('sends links to the old single page to their section', () => {
  expect(sectionOfAnchor('#blocks')).toBe('privacy');
  expect(sectionOfAnchor('#server-setup')).toBe('server');
  expect(sectionOfAnchor('#network')).toBe('server');
  for (const hash of ['', '#', '#other', '#constructor']) expect(sectionOfAnchor(hash)).toBeUndefined();
});
