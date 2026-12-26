import { levelOf } from './level';

it('puts pages and lists before the content they lead to', () => {
  expect(levelOf('/', {})).toBe('page');
  expect(levelOf('/friends', {})).toBe('page');
  expect(levelOf('/groups', {})).toBe('list');
  expect(levelOf('/groups', { visit: 4, list: true })).toBe('list');
  expect(levelOf('/groups', { visit: 5 })).toBe('content');
  expect(levelOf('/settings', {})).toBe('list');
  expect(levelOf('/settings/profile', {})).toBe('content');
});

it('keeps the tabs beside the page that adds the first group', () => {
  expect(levelOf('/groups', { visit: 1 }, true)).toBe('page');
  expect(levelOf('/groups', {}, true)).toBe('page');
  expect(levelOf('/settings/profile', {}, true)).toBe('content');
});
