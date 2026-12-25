import { fireEvent, render, screen } from '@testing-library/react';

import { MessageBox } from './message-box';

it('gives the second click on "Send" to nobody, when something else is there by then', () => {
  const sent = vi.fn((event: React.FormEvent) => event.preventDefault());
  const opened = vi.fn();
  render(
    <form onSubmit={sent}>
      <MessageBox ready><button type="button" onClick={opened}>Add an emoji</button></MessageBox>
    </form>,
  );
  const at = { detail: 1, clientX: 500, clientY: 700 };
  fireEvent.click(screen.getByRole('button', { name: 'Send' }), at);
  const next = screen.getByRole('button', { name: 'Add an emoji' });
  // The cursor stays in the text.
  expect(fireEvent.mouseDown(next, at)).toBe(false);
  fireEvent.click(next, at);
  expect(sent).toHaveBeenCalledTimes(1);
  expect(opened).not.toHaveBeenCalled();
});
