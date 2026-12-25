import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';

import { Badge } from './badge';
import { Tabs } from './tabs';

const pages = [
  { value: 'chat', label: 'Chat', badge: <Badge count={2} /> },
  { value: 'people', label: 'People' },
  { value: 'stats', label: 'Stats' },
] as const;

function Panel() {
  const [page, setPage] = useState<(typeof pages)[number]['value']>('chat');
  return <Tabs label="Room" value={page} tabs={pages} onChange={setPage}>This is {page}.</Tabs>;
}

const tab = (name: string) => screen.getByRole('tab', { name });
const type = (key: string) => fireEvent.keyDown(document.activeElement!, { key });

describe('Tabs', () => {
  it('shows the page of the current tab', () => {
    render(<Panel />);
    expect(screen.getByRole('tablist', { name: 'Room' })).toBeVisible();
    expect(tab('Chat')).toHaveAttribute('aria-selected', 'true');
    fireEvent.click(tab('People'));
    expect(tab('People')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tabpanel', { name: 'People' })).toHaveTextContent('This is people.');
  });

  it('is one stop for Tab, and the arrows, Home and End switch pages', () => {
    render(<Panel />);
    expect(screen.getAllByRole('tab').map((each) => each.tabIndex)).toEqual([0, -1, -1]);
    tab('Chat').focus();
    type('ArrowRight');
    expect(tab('People')).toHaveFocus();
    expect(screen.getByRole('tabpanel')).toHaveTextContent('This is people.');
    type('End');
    expect(tab('Stats')).toHaveFocus();
    type('ArrowRight');
    expect(tab('Chat')).toHaveFocus();
    type('ArrowLeft');
    expect(tab('Stats')).toHaveFocus();
    type('Home');
    expect(tab('Chat')).toHaveFocus();
  });

  it('leaves other keys to the page', () => {
    render(<Panel />);
    tab('Chat').focus();
    expect(type('ArrowDown')).toBe(true);
    expect(tab('Chat')).toHaveAttribute('aria-selected', 'true');
  });

  it('is described by its badge, so the name stays the same', () => {
    render(<Panel />);
    expect(tab('Chat')).toHaveAccessibleDescription('2 unread');
  });
});
