import { toggleUnreadList } from './unread-list-machine';

it('expands the summary and collapses it again', () => {
  const expanded = toggleUnreadList({ kind: 'summary' });
  expect(expanded).toEqual({ kind: 'expanded' });
  expect(toggleUnreadList(expanded)).toEqual({ kind: 'summary' });
});
